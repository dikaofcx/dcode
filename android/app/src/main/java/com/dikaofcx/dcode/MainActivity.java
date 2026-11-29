package com.dikaofcx.dcode;

import android.app.Activity;
import android.Manifest;
import android.app.PendingIntent;
import android.content.pm.PackageManager;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageInfo;
import android.provider.Settings;
import org.json.JSONArray;
import org.json.JSONObject;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.database.Cursor;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.content.Context;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;
import java.util.zip.ZipOutputStream;

public final class MainActivity extends Activity {
    private static final int REQUEST_IMPORT = 101;
    private static final int REQUEST_EXPORT = 102;
    private static final int REQUEST_TREE = 103;
    private static final int REQUEST_INSTALL_PERMISSION = 104;
    private static final int REQUEST_RECORD_AUDIO = 105;
    private static final int REQUEST_ATTACHMENT_IMAGE = 106;
    private static final int REQUEST_ATTACHMENT_TEXT = 107;
    private static final String UPDATE_MANIFEST = "pending_update_manifest";
    private static final String UPDATE_PATH = "pending_update_path";
    private static final int COLOR_BG = Color.rgb(11, 14, 18);
    private static final int COLOR_SURFACE = Color.rgb(20, 25, 31);
    private static final int COLOR_SURFACE_2 = Color.rgb(29, 35, 43);
    private static final int COLOR_TEXT = Color.rgb(236, 239, 232);
    private static final int COLOR_MUTED = Color.rgb(149, 160, 169);
    private static final int COLOR_ACCENT = Color.rgb(182, 243, 106);
    private static final int MAX_IMAGE_ATTACHMENT_BYTES = 4_000_000;
    private static final int MAX_TEXT_ATTACHMENT_BYTES = 48 * 1024;
    private static final int MAX_IMPORT_ENTRIES = 10000;
    private static final long MAX_IMPORT_BYTES = 256L * 1024L * 1024L;
    private static final String PREFS = "dcode-settings";

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private LinearLayout root;
    private LinearLayout messages;
    private TextView emptyState;
    private TextView status;
    private TextView projectLabel;
    private EditText promptInput;
    private TextView sendButton;
    private TextView voiceButton;
    private File workspace;
    private long sessionId;
    private String projectName = "On-device project";
    private boolean busy;
    private boolean projectOperation;
    private Uri projectTree;
    private final ProjectWorkspaceManager workspaceManager = new ProjectWorkspaceManager(this);
    private LocalVoiceChat localVoiceChat;
    private AlertDialog voiceDialog;
    private TextView voiceStatus;
    private boolean voiceModeActive;
    private boolean speakNextResponse;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Window window = getWindow();
        window.setStatusBarColor(COLOR_BG);
        window.setNavigationBarColor(COLOR_BG);
        if (Build.VERSION.SDK_INT >= 29) {
            window.setNavigationBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        }
        workspace = new File(getFilesDir(), "workspace");
        File rollback = new File(getFilesDir(), "workspace-import-rollback");
        if (!workspace.exists() && rollback.isDirectory()) rollback.renameTo(workspace);
        else if (workspace.exists() && rollback.exists()) deleteRecursively(rollback);
        if (!workspace.exists()) workspace.mkdirs();
        buildUi();
        createSession();
    }

    private void buildUi() {
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(COLOR_BG);
        root.setPadding(dp(18), dp(8), dp(18), dp(10));
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            int left = 0;
            int top = 0;
            int right = 0;
            int bottom = 0;
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets bars = insets.getInsets(WindowInsets.Type.systemBars());
                left = bars.left;
                top = bars.top;
                right = bars.right;
                bottom = bars.bottom;
            } else {
                left = insets.getSystemWindowInsetLeft();
                top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight();
                bottom = insets.getSystemWindowInsetBottom();
            }
            root.setPadding(dp(18) + left, dp(8) + top, dp(18) + right, dp(10) + bottom);
            return insets;
        });

        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView mark = actionButton("D", COLOR_ACCENT, COLOR_BG);
        mark.setTextSize(22);
        mark.setOnClickListener(v -> showSidebar());
        mark.setGravity(Gravity.CENTER);
        mark.setBackground(round(COLOR_ACCENT, 24));
        header.addView(mark, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout identity = new LinearLayout(this);
        identity.setOrientation(LinearLayout.VERTICAL);
        identity.setPadding(dp(12), 0, 0, 0);
        TextView title = text("dcode", 20, COLOR_TEXT, true);
        TextView subtitle = text("RUST CODING AGENT", 10, COLOR_MUTED, true);
        identity.addView(title);
        identity.addView(subtitle);
        header.addView(identity, new LinearLayout.LayoutParams(0, -2, 1));
        status = text("READY", 10, COLOR_ACCENT, true);
        status.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
        header.addView(status);
        root.addView(header, new LinearLayout.LayoutParams(-1, dp(54)));

        TextView intro = text("Ask anything. Get clear, practical help — coding is optional.", 13, COLOR_MUTED, false);
        intro.setPadding(0, dp(8), 0, dp(12));
        root.addView(intro);

        LinearLayout actions = new LinearLayout(this);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        TextView projectButton = actionButton("PROJECT", COLOR_SURFACE_2, COLOR_TEXT);
        projectButton.setOnClickListener(v -> chooseProjectTree());
        TextView settingsButton = actionButton("SETTINGS", COLOR_SURFACE_2, COLOR_TEXT);
        settingsButton.setOnClickListener(v -> showSettings());
        TextView exportButton = actionButton("EXPORT ZIP", COLOR_SURFACE_2, COLOR_TEXT);
        exportButton.setOnClickListener(v -> chooseExportLocation());
        actions.addView(projectButton, new LinearLayout.LayoutParams(0, dp(48), 1));
        actions.addView(settingsButton, spacedButtonParams());
        actions.addView(exportButton, spacedButtonParams());
        root.addView(actions);

        projectLabel = text(projectName, 11, COLOR_ACCENT, true);
        projectLabel.setPadding(dp(2), dp(10), dp(2), dp(8));
        root.addView(projectLabel);

        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        messages = new LinearLayout(this);
        messages.setOrientation(LinearLayout.VERTICAL);
        messages.setPadding(0, dp(6), 0, dp(12));
        emptyState = text("Start with a task like:\n\n• Explain this project\n• Find and fix a bug\n• Add a feature\n\nImport a project ZIP above, or start with an empty workspace. Your files stay in this app until you export them.", 15, COLOR_MUTED, false);
        emptyState.setPadding(dp(16), dp(18), dp(16), dp(18));
        emptyState.setBackground(round(COLOR_SURFACE, 18));
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
        scroll.addView(messages);
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));

        LinearLayout composer = new LinearLayout(this);
        composer.setGravity(Gravity.BOTTOM | Gravity.CENTER_VERTICAL);
        composer.setPadding(dp(10), dp(8), dp(8), dp(8));
        composer.setBackground(round(COLOR_SURFACE, 18));
        promptInput = new EditText(this);
        promptInput.setTextColor(COLOR_TEXT);
        promptInput.setHintTextColor(COLOR_MUTED);
        promptInput.setHint("Ask a question or describe what you need…");
        promptInput.setTextSize(15);
        promptInput.setPadding(dp(8), dp(8), dp(8), dp(8));
        promptInput.setBackgroundColor(Color.TRANSPARENT);
        promptInput.setGravity(Gravity.TOP | Gravity.START);
        promptInput.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        promptInput.setImeOptions(EditorInfo.IME_ACTION_SEND | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        promptInput.setMaxLines(5);
        promptInput.setMinLines(1);
        promptInput.setOnEditorActionListener((view, actionId, event) -> {
            boolean send = actionId == EditorInfo.IME_ACTION_SEND
                    || (event != null && event.getKeyCode() == KeyEvent.KEYCODE_ENTER && event.isShiftPressed());
            if (send) {
                sendPrompt();
                return true;
            }
            return false;
        });
        TextView attachButton = text("+", 27, COLOR_TEXT, false);
        attachButton.setGravity(Gravity.CENTER);
        attachButton.setContentDescription("Attach an image or text document");
        attachButton.setBackground(round(COLOR_SURFACE_2, 24));
        attachButton.setOnClickListener(v -> showAttachmentOptions());
        LinearLayout.LayoutParams attachParams = new LinearLayout.LayoutParams(dp(48), dp(48));
        attachParams.rightMargin = dp(7);
        composer.addView(attachButton, attachParams);

        voiceButton = text("\u260e", 23, COLOR_BG, true);
        voiceButton.setGravity(Gravity.CENTER);
        voiceButton.setContentDescription("Start local voice conversation");
        voiceButton.setBackground(round(COLOR_ACCENT, 24));
        voiceButton.setOnClickListener(v -> startVoiceConversation());
        LinearLayout.LayoutParams voiceParams = new LinearLayout.LayoutParams(dp(48), dp(48));
        voiceParams.rightMargin = dp(7);
        composer.addView(voiceButton, voiceParams);
        composer.addView(promptInput, new LinearLayout.LayoutParams(0, -2, 1));
        sendButton = text("SEND", 12, COLOR_BG, true);
        sendButton.setGravity(Gravity.CENTER);
        sendButton.setBackground(round(COLOR_ACCENT, 14));
        sendButton.setOnClickListener(v -> sendPrompt());
        composer.addView(sendButton, new LinearLayout.LayoutParams(dp(68), dp(48)));
        LinearLayout.LayoutParams composerParams = new LinearLayout.LayoutParams(-1, -2);
        composerParams.topMargin = dp(10);
        root.addView(composer, composerParams);

        TextView privacy = text("API requests use your configured endpoint. Approval is required for sensitive actions.", 10, COLOR_MUTED, false);
        privacy.setGravity(Gravity.CENTER);
        privacy.setPadding(dp(4), dp(8), dp(4), 0);
        root.addView(privacy);
        setContentView(root);
        root.requestApplyInsets();
    }

    private LinearLayout.LayoutParams spacedButtonParams() {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, dp(48), 1);
        params.leftMargin = dp(7);
        return params;
    }

    private TextView actionButton(String label, int background, int foreground) {
        TextView view = text(label, 10, foreground, true);
        view.setGravity(Gravity.CENTER);
        view.setBackground(round(background, 13));
        return view;
    }

    private TextView text(String value, float size, int color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        if (bold) {
            view.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        }
        return view;
    }

    private GradientDrawable round(int color, int radiusDp) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp(radiusDp));
        return shape;
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private void createSession() {
        closeSession();
        try {
            String model = getPreferences(MODE_PRIVATE).getString("model", "gpt-4o-mini");
            String baseUrl = getPreferences(MODE_PRIVATE).getString("base_url", "https://api.openai.com/v1");
            String protocol = getPreferences(MODE_PRIVATE).getString("protocol", "openai");
            String visionModel = getPreferences(MODE_PRIVATE).getString("vision_model", "");
            String apiKey = SecretStore.read(this);
            sessionId = DcodeBridge.nativeCreateSession(
                    workspace.getAbsolutePath(), model, baseUrl, apiKey, protocol, visionModel, this);
            status.setText("READY · PRIVATE WORKSPACE");
        } catch (Throwable error) {
            sessionId = 0;
            status.setText("ENGINE UNAVAILABLE");
            Toast.makeText(this, "Could not start dcode: " + error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void closeSession() {
        if (sessionId != 0) {
            try {
                DcodeBridge.nativeCloseSession(sessionId);
            } catch (Throwable ignored) {
            }
            sessionId = 0;
        }
    }

    private void sendPrompt() {
        if (busy || projectOperation) {
            speakNextResponse = false;
            if (voiceModeActive) toast("Wait for the current response before speaking again.");
            else if (projectOperation) toast("Wait for the current file operation to finish.");
            return;
        }
        String prompt = promptInput.getText().toString().trim();
        if (prompt.isEmpty()) {
            speakNextResponse = false;
            return;
        }
        if (sessionId == 0) {
            speakNextResponse = false;
            Toast.makeText(this, "The dcode engine is not ready. Check the app build.", Toast.LENGTH_LONG).show();
            return;
        }
        if (SecretStore.read(this).isEmpty()) {
            speakNextResponse = false;
            showSettings();
            Toast.makeText(this, "Add an API key in Settings to start.", Toast.LENGTH_SHORT).show();
            return;
        }
        promptInput.setText("");
        appendMessage("YOU", prompt, true);
        busy = true;
        promptInput.setEnabled(false);
        sendButton.setText("WAIT");
        sendButton.setAlpha(0.65f);
        status.setText("THINKING…");
        long activeSession = sessionId;
        worker.execute(() -> {
            String response;
            try {
                response = DcodeBridge.nativePrompt(activeSession, prompt);
                if (response == null || response.trim().isEmpty()) {
                    response = "No response returned.";
                }
            } catch (Throwable error) {
                response = "Dcode error: " + error.getMessage();
            }
            String finalResponse = response;
            runOnUiThread(() -> {
                if (isFinishing()) {
                    return;
                }
                appendMessage("DCODE", finalResponse, false);
                busy = false;
                promptInput.setEnabled(true);
                sendButton.setText("SEND");
                sendButton.setAlpha(1f);
                status.setText("READY · PRIVATE WORKSPACE");
                boolean shouldSpeak = speakNextResponse;
                speakNextResponse = false;
                if (shouldSpeak && voiceModeActive && localVoiceChat != null) {
                    localVoiceChat.speak(finalResponse);
                } else if (!voiceModeActive) {
                    promptInput.requestFocus();
                    ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE))
                            .showSoftInput(promptInput, InputMethodManager.SHOW_IMPLICIT);
                }
            });
        });
    }

    private void startVoiceConversation() {
        if (!LocalVoiceChat.isOfflineRecognitionAvailable(this)) {
            new AlertDialog.Builder(this)
                    .setTitle("Offline voice is unavailable")
                    .setMessage("Dcode will not fall back to an online speech service. On-device recognition requires Android 12+ and a local recognizer installed on this device. You can still use text chat.")
                    .setPositiveButton("OK", null)
                    .show();
            return;
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_RECORD_AUDIO);
            return;
        }
        openVoicePanel();
    }

    private void openVoicePanel() {
        if (voiceModeActive) return;
        voiceModeActive = true;
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(dp(22), dp(8), dp(22), dp(8));
        TextView privacy = text("Only the text you speak is sent to your configured AI endpoint. Speech recognition is on-device; no online recognizer fallback is used. The microphone starts only when you tap Listen.", 13, COLOR_MUTED, false);
        privacy.setPadding(0, 0, 0, dp(12));
        voiceStatus = text("Preparing offline voice…", 13, COLOR_TEXT, false);
        voiceStatus.setPadding(0, 0, 0, dp(12));
        Button listen = new Button(this);
        listen.setText("Listen once");
        listen.setOnClickListener(v -> {
            if (localVoiceChat != null) localVoiceChat.listenOnce();
        });
        panel.addView(privacy);
        panel.addView(voiceStatus);
        panel.addView(listen, new LinearLayout.LayoutParams(-1, dp(48)));

        voiceDialog = new AlertDialog.Builder(this)
                .setTitle("Local voice chat")
                .setView(panel)
                .setNegativeButton("End voice chat", null)
                .create();
        voiceDialog.setOnDismissListener(dialog -> finishVoiceConversation());
        voiceDialog.show();
        localVoiceChat = new LocalVoiceChat(this, new LocalVoiceChat.Listener() {
            @Override public void onStatus(String message) {
                runOnUiThread(() -> {
                    if (voiceStatus != null && voiceDialog != null && voiceDialog.isShowing()) voiceStatus.setText(message);
                });
            }
            @Override public void onTranscript(String transcript) {
                runOnUiThread(() -> {
                    if (!voiceModeActive || isFinishing()) return;
                    if (voiceStatus != null) voiceStatus.setText("Heard: " + transcript + "\nSending text to the configured model…");
                    promptInput.setText(transcript);
                    speakNextResponse = true;
                    sendPrompt();
                });
            }
        });
        localVoiceChat.prepare();
    }

    private void finishVoiceConversation() {
        voiceModeActive = false;
        speakNextResponse = false;
        if (localVoiceChat != null) {
            localVoiceChat.close();
            localVoiceChat = null;
        }
        voiceStatus = null;
        voiceDialog = null;
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQUEST_RECORD_AUDIO) {
            if (grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
                openVoicePanel();
            } else {
                toast("Microphone permission was not granted. Dcode did not start listening.");
            }
        }
    }

    private void appendMessage(String speaker, String content, boolean user) {
        if (emptyState != null && emptyState.getParent() == messages) {
            messages.removeView(emptyState);
        }
        TextView label = text(speaker, 10, user ? COLOR_ACCENT : COLOR_MUTED, true);
        label.setPadding(dp(3), dp(10), dp(3), dp(5));
        TextView body = text(content, 14, COLOR_TEXT, false);
        body.setTextIsSelectable(true);
        body.setPadding(dp(14), dp(12), dp(14), dp(12));
        body.setBackground(round(user ? COLOR_SURFACE_2 : COLOR_SURFACE, 16));
        LinearLayout.LayoutParams bodyParams = new LinearLayout.LayoutParams(-1, -2);
        messages.addView(label);
        messages.addView(body, bodyParams);
        messages.post(() -> {
            if (messages.getParent() instanceof ScrollView) {
                ((ScrollView) messages.getParent()).fullScroll(View.FOCUS_DOWN);
            }
        });
    }


    private void toast(String message) { Toast.makeText(this, message, Toast.LENGTH_LONG).show(); }

    private void resetConversation() {
        messages.removeAllViews();
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
    }

    private void showSidebar() {
        String[] items = {"Resume session", "Choose project folder…", "Sync changes to selected folder…", "Import ZIP…", "Export ZIP…", "Server & tunnel", "Check for updates…", "Settings"};
        new AlertDialog.Builder(this).setTitle("Dcode").setItems(items, (d, which) -> {
            if (which == 0) showSessions();
            else if (which == 1) chooseProjectTree();
            else if (which == 2) syncBack();
            else if (which == 3) chooseProjectZip();
            else if (which == 4) chooseExportLocation();
            else if (which == 5) showServer();
            else if (which == 6) checkUpdate();
            else showSettings();
        }).show();
    }

    private void showSessions() {
        worker.execute(() -> {
            final String json;
            try { json = DcodeBridge.nativeListSessions(workspace.getAbsolutePath()); }
            catch (Throwable t) { runOnUiThread(() -> toast("Could not load sessions: " + t.getMessage())); return; }
            runOnUiThread(() -> {
                try {
                    JSONArray rows = new JSONObject(json).optJSONArray("sessions");
                    if (rows == null || rows.length() == 0) { new AlertDialog.Builder(this).setTitle("Sessions").setMessage("No saved sessions found.").setPositiveButton("New session",(d,w)->createSession()).setNegativeButton("Close",null).show(); return; }
                    String[] labels = new String[rows.length()]; final String[] ids = new String[rows.length()];
                    for (int i=0;i<rows.length();i++) { JSONObject row=rows.getJSONObject(i); ids[i]=row.optString("id"); String prompt=row.optString("prompt"); if(prompt.length()>72)prompt=prompt.substring(0,69)+"…"; labels[i]=row.optString("model","model")+" · "+(prompt.isEmpty()?"Saved session":prompt)+" · "+row.optInt("message_count")+" messages"; }
                    new AlertDialog.Builder(this).setTitle("Resume a session").setItems(labels,(d,w)->resumeSession(ids[w])).setNegativeButton("Close",null).show();
                } catch (Exception e) { toast("Could not parse session list."); }
            });
        });
    }

    private void resumeSession(String savedId) {
        if (savedId == null || savedId.isEmpty()) { toast("Session ID is missing."); return; }
        worker.execute(() -> { final String result; try { result=DcodeBridge.nativeResumeSession(sessionId,savedId); } catch(Throwable e) { runOnUiThread(()->toast("Resume failed: "+e.getMessage())); return; }
            runOnUiThread(() -> { status.setText("SESSION RESUMED · CONTINUE BELOW"); appendMessage("DCODE", "Resumed saved session " + savedId + (result==null||result.isEmpty()?"":"\n"+result), false); toast("Session resumed. You can continue in the composer."); });
        });
    }

    private void syncBack() {
        if (projectTree == null) { toast("Choose a project folder first."); return; }
        new AlertDialog.Builder(this).setTitle("Sync changes to folder?").setMessage("This explicitly writes changed and new files to the selected folder. External conflicts stop the sync; no automatic write-back occurs.")
                .setNegativeButton("Cancel", null).setPositiveButton("Sync", (d,w) -> worker.execute(() -> {
                    ProjectWorkspaceManager.OperationResult r = workspaceManager.syncBack(projectTree, workspace, null);
                    runOnUiThread(() -> toast(r.message + (r.conflicts.isEmpty() ? "" : " Conflicts: " + r.conflicts.size())));
                })).show();
    }

    private void showServer() {
        String password = getPreferences(MODE_PRIVATE).getString("server_password", "DK123");
        EditText pw = formField("Server password", password, InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        EditText port = formField("Port", "4096", InputType.TYPE_CLASS_NUMBER);
        String[] actions = {"Start server", "Stop server", "Status and port", "View logs", "Start public tunnel…", "Stop tunnel", "Create pairing code", "Save server password"};
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(20), 0, dp(20), 0);
        box.addView(port);
        box.addView(pw);
        new AlertDialog.Builder(this).setTitle("Server & tunnel").setView(box).setItems(actions, (dialog, action) -> {
            final String selectedPassword = pw.getText().toString();
            final int requestedPort;
            if (action == 0) {
                try {
                    requestedPort = Integer.parseInt(port.getText().toString());
                    if (requestedPort < 0 || requestedPort > 65535) throw new NumberFormatException();
                } catch (NumberFormatException error) {
                    toast("Port must be between 0 and 65535.");
                    return;
                }
                if (selectedPassword.isEmpty()) {
                    toast("Server password cannot be empty.");
                    return;
                }
                getPreferences(MODE_PRIVATE).edit().putString("server_password", selectedPassword).apply();
                runServerAction(action, selectedPassword, requestedPort);
            } else if (action == 4) {
                boolean weakPassword = "DK123".equals(selectedPassword) || selectedPassword.length() < 12;
                String warning = "A Quick Tunnel exposes this authenticated server to the public internet until you stop it. It never starts automatically.";
                if (weakPassword) warning += "\n\nThe current password is short/default; change it before exposing sensitive project files.";
                new AlertDialog.Builder(this).setTitle("Start tunnel only when needed?")
                        .setMessage(warning).setNegativeButton("Cancel", null)
                        .setPositiveButton("Start tunnel", (d, w) -> runServerAction(action, selectedPassword, 0)).show();
            } else {
                runServerAction(action, selectedPassword, 0);
            }
        }).setNegativeButton("Close", null).show();
    }

    private void runServerAction(int action, String password, int port) {
        worker.execute(() -> {
            String result;
            try {
                if (action == 0) {
                    result = DcodeBridge.nativeStartServer(workspace.getAbsolutePath(), port, password);
                } else if (action == 1) {
                    DcodeBridge.nativeStopServer();
                    result = "Server stopped.";
                } else if (action == 2) {
                    result = DcodeBridge.nativeServerStatus();
                } else if (action == 3) {
                    result = DcodeBridge.nativeServerLogs();
                } else if (action == 4) {
                    result = DcodeBridge.nativeStartTunnel();
                } else if (action == 5) {
                    DcodeBridge.nativeStopTunnel();
                    result = "Tunnel stopped.";
                } else if (action == 6) {
                    result = DcodeBridge.nativeCreatePairingCode(password);
                } else {
                    getPreferences(MODE_PRIVATE).edit().putString("server_password", password).apply();
                    JSONObject current = new JSONObject(DcodeBridge.nativeServerStatus());
                    if (current.optBoolean("running")) {
                        result = DcodeBridge.nativeSetServerPassword(password);
                    } else {
                        result = "Server password saved for the next start. Default is DK123.";
                    }
                }
            } catch (Throwable error) {
                result = "Server action failed: " + error.getMessage();
            }
            String message = result;
            runOnUiThread(() -> showServerResult(action, message));
        });
    }

    private void showServerResult(int action, String result) {
        String title = "Server";
        String message = result;
        try {
            JSONObject data = new JSONObject(result);
            if (!data.optBoolean("ok", true)) {
                message = data.optString("error", "Server action failed.");
            } else if (action == 0) {
                title = "Server started";
                message = "Listening on http://" + data.optString("host", "127.0.0.1") + ":" + data.optInt("port") + ".\nAuthentication is required.";
            } else if (action == 2) {
                title = "Server status";
                message = data.optBoolean("running")
                        ? "Running at http://" + data.optString("host", "127.0.0.1") + ":" + data.optInt("port") + "\nTunnel: " + data.optString("tunnel_url", "off")
                        : "Server is stopped.\nTunnel: " + data.optString("tunnel_url", "off");
            } else if (action == 3) {
                title = "Recent server logs";
                JSONArray entries = data.optJSONArray("logs");
                StringBuilder lines = new StringBuilder();
                if (entries != null) for (int i = 0; i < entries.length(); i++) lines.append(entries.optString(i)).append('\n');
                message = lines.length() == 0 ? "No recent logs." : lines.toString();
            } else if (action == 4) {
                title = "Quick Tunnel started";
                message = "Public URL: " + data.optString("url") + "\n\nStop the tunnel when you are done.";
            } else if (action == 6) {
                title = "One-time pairing code";
                message = data.optString("code") + "\n\nExpires in five minutes and can be used once. Keep it private.";
            } else if (action == 7) {
                title = "Password saved";
                message = data.optBoolean("ok") ? "Live server password changed; previous sessions and pairing codes were revoked." : data.optString("error");
            }
        } catch (Exception ignored) {
            if (action == 1) title = "Server stopped";
            if (action == 5) title = "Tunnel stopped";
        }
        new AlertDialog.Builder(this).setTitle(title).setMessage(message).setPositiveButton("OK", null).show();
    }

    private void accessibilityMenu() {
        DcodeAccessibilityService svc = DcodeAccessibilityService.getInstance();
        if (svc == null) {
            new AlertDialog.Builder(this).setTitle("Enable accessibility actions?").setMessage("Dcode's accessibility service is currently disabled. Enable it only if you choose to; Android will show the system settings page. Dcode does not read events in the background.")
                .setNegativeButton("Not now",null).setPositiveButton("Open accessibility settings",(d,w)->startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))).show(); return;
        }
        String[] acts={"Read visible text", "Tap exact visible text", "Type into focused field", "Back", "Open a launcher app…"};
        new AlertDialog.Builder(this).setTitle("Approve one action").setMessage("No background reading. Each action needs separate approval.").setItems(acts,(d,w)->{
            if(w==4){ showLauncherApps(); return; }
            EditText input=new EditText(this); if(w==1)input.setHint("Exact visible text"); if(w==2)input.setHint("Text to type");
            Runnable action=()->{ DcodeAccessibilityService current=DcodeAccessibilityService.getInstance(); if(current==null){toast("Service is disabled. Enable it in Accessibility settings.");return;}
                if(w==0){String visible=current.readVisibleText();new AlertDialog.Builder(this).setTitle("Visible text").setMessage(visible.isEmpty()?"No readable visible text.":visible).setPositiveButton("OK",null).show();}
                else {boolean ok=w==1?current.clickExactText(input.getText().toString()):w==2?current.typeIntoFocusedField(input.getText().toString()):current.goBack();toast(ok?"Action completed.":"Action was not possible.");}};
            if(w==0||w==3)new AlertDialog.Builder(this).setTitle("Approve this action once?").setPositiveButton("Approve once",(x,y)->action.run()).setNegativeButton("Cancel",null).show();
            else new AlertDialog.Builder(this).setTitle("Review action").setView(input).setPositiveButton("Review & approve",(x,y)->new AlertDialog.Builder(this).setMessage("Approve this one-time action?").setPositiveButton("Approve once",(a,b)->action.run()).setNegativeButton("Cancel",null).show()).setNegativeButton("Cancel",null).show();
        }).setNeutralButton("Manage in Android settings",(d,w)->startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))).setNegativeButton("Close",null).show();
    }

    private void showLauncherApps() {
        java.util.List<android.content.pm.ResolveInfo> apps=getPackageManager().queryIntentActivities(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER),0);
        java.util.ArrayList<android.content.pm.ResolveInfo> usable=new java.util.ArrayList<>(); for(android.content.pm.ResolveInfo r:apps) if(r.activityInfo!=null&&!getPackageName().equals(r.activityInfo.packageName))usable.add(r);
        if(usable.isEmpty()){toast("No launchable apps found.");return;} String[] names=new String[usable.size()]; for(int i=0;i<names.length;i++)names[i]=usable.get(i).loadLabel(getPackageManager()).toString();
        new AlertDialog.Builder(this).setTitle("Choose app to open").setItems(names,(d,w)->new AlertDialog.Builder(this).setMessage("Open "+names[w]+" now?").setPositiveButton("Open",(x,y)->{android.content.pm.ResolveInfo r=usable.get(w); Intent i=new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setClassName(r.activityInfo.packageName,r.activityInfo.name);startActivity(i);}).setNegativeButton("Cancel",null).show()).setNegativeButton("Cancel",null).show();
    }

    private void checkUpdate() {
        worker.execute(() -> {
            try {
                PackageInfo info = getPackageManager().getPackageInfo(getPackageName(), 0);
                int installedCode = Build.VERSION.SDK_INT >= 28 ? (int) info.getLongVersionCode() : info.versionCode;
                JSONObject data = new JSONObject(DcodeBridge.nativeCheckUpdate(installedCode, Build.VERSION.SDK_INT));
                if (!data.optBoolean("available")) {
                    runOnUiThread(() -> toast(data.optString("error", "Dcode is up to date.")));
                    return;
                }
                JSONObject manifest = data.optJSONObject("manifest");
                if (manifest == null) manifest = new JSONObject();
                final String manifestJson = manifest.toString();
                long sizeBytes = manifest.optLong("size_bytes", -1);
                String sizeLabel = sizeBytes > 0
                        ? String.format(java.util.Locale.US, "%.2f MiB", sizeBytes / (1024.0 * 1024.0))
                        : "unknown";
                String version = manifest.optString("version_name", manifest.optString("version", "unknown"));
                String detail = "Version: " + version + "\nSHA-256: " + manifest.optString("sha256", "unknown")
                        + "\nSize: " + sizeLabel
                        + "\n\nDownload and install this update? Android will ask you to confirm installation.";
                runOnUiThread(() -> new AlertDialog.Builder(this).setTitle("Update available").setMessage(detail)
                        .setNegativeButton("Not now", null)
                        .setPositiveButton("Download", (dialog, which) -> downloadUpdate(manifestJson)).show());
            } catch (Throwable error) {
                runOnUiThread(() -> toast("Update check failed: " + error.getMessage()));
            }
        });
    }
    private void downloadUpdate(String manifest) {
        worker.execute(() -> { try { JSONObject r=new JSONObject(DcodeBridge.nativeDownloadUpdate(manifest,getCacheDir().getAbsolutePath())); if(!r.optBoolean("ok"))throw new Exception(r.optString("error","download failed")); String path=r.optString("path"); if(path.isEmpty())throw new Exception("No downloaded APK path was returned."); getPreferences(MODE_PRIVATE).edit().putString(UPDATE_MANIFEST,manifest).putString(UPDATE_PATH,path).apply(); runOnUiThread(()->continueInstallIfAllowed()); } catch(Throwable e){runOnUiThread(()->toast("Download failed: "+e.getMessage()));} });
    }
    private void continueInstallIfAllowed() {
        String path=getPreferences(MODE_PRIVATE).getString(UPDATE_PATH,""); if(path.isEmpty())return;
        if(Build.VERSION.SDK_INT>=26&&!getPackageManager().canRequestPackageInstalls()){startActivityForResult(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,Uri.parse("package:"+getPackageName())),REQUEST_INSTALL_PERMISSION);return;}
        worker.execute(()->installCachedApk(path));
    }
    private void installCachedApk(String path) {
        PackageInstaller installer=getPackageManager().getPackageInstaller(); int id=-1;
        try { File apk=new File(path); if(!apk.isFile())throw new Exception("Downloaded APK is missing."); PackageInstaller.SessionParams params=new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL); params.setAppPackageName("com.dikaofcx.dcode"); id=installer.createSession(params); try(PackageInstaller.Session session=installer.openSession(id); InputStream in=new FileInputStream(apk); OutputStream out=session.openWrite("base.apk",0,apk.length())){byte[] b=new byte[65536];int n;while((n=in.read(b))!=-1)out.write(b,0,n);session.fsync(out); Intent callback=new Intent(this,UpdateInstallReceiver.class).setAction(UpdateInstallReceiver.ACTION_INSTALL_STATUS); PendingIntent pi=PendingIntent.getBroadcast(this,0,callback,PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_MUTABLE); session.commit(pi.getIntentSender());} } catch(Throwable e){if(id>=0)try{installer.abandonSession(id);}catch(Throwable ignored){} runOnUiThread(()->toast("Install preparation failed: "+e.getMessage()));}
    }

    private void showSettings() {
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(22), dp(8), dp(22), dp(4));
        EditText model = formField("Model", getPreferences(MODE_PRIVATE).getString("model", "gpt-4o-mini"), InputType.TYPE_CLASS_TEXT);
        EditText baseUrl = formField("OpenAI-compatible HTTPS API base URL", getPreferences(MODE_PRIVATE).getString("base_url", "https://api.openai.com/v1"), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        EditText protocol = formField("Protocol: openai, anthropic, or google", getPreferences(MODE_PRIVATE).getString("protocol", "openai"), InputType.TYPE_CLASS_TEXT);
        EditText visionModel = formField("Optional vision adapter model (same provider settings)", getPreferences(MODE_PRIVATE).getString("vision_model", ""), InputType.TYPE_CLASS_TEXT);
        EditText apiKey = formField("API key (kept encrypted on this device)", "", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        apiKey.setHint(SecretStore.read(this).isEmpty() ? "Paste API key" : "Saved securely · blank keeps current key");
        CheckBox clearKey = new CheckBox(this);
        clearKey.setText("Remove the saved API key");
        clearKey.setTextColor(COLOR_MUTED);
        clearKey.setTextSize(13);
        form.addView(model);
        form.addView(baseUrl);
        form.addView(apiKey);
        form.addView(clearKey);
        form.addView(protocol);
        form.addView(visionModel);
        TextView access = actionButton("ACCESSIBILITY ACTIONS", COLOR_SURFACE_2, COLOR_TEXT);
        access.setPadding(dp(12), dp(12), dp(12), dp(12)); access.setOnClickListener(v -> accessibilityMenu()); form.addView(access);
        TextView note = text("Server password is stored in app preferences (default DK123). Accessibility actions require per-action approval.\n\nImages up to 4 MB can be analyzed by a vision-capable primary model, or by the optional vision adapter model using the same endpoint, protocol, and API key. Selected content is sent only when you submit a prompt.", 12, COLOR_MUTED, false);
        note.setPadding(0, dp(7), 0, 0);
        form.addView(note);

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("Provider settings")
                .setView(form)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Save", null)
                .create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            String nextModel = model.getText().toString().trim();
            String nextBase = baseUrl.getText().toString().trim();
            String nextProtocol = protocol.getText().toString().trim().toLowerCase(java.util.Locale.ROOT);
            String nextVisionModel = visionModel.getText().toString().trim();
            if (nextModel.isEmpty() || nextBase.isEmpty()) {
                Toast.makeText(this, "Model and endpoint are required.", Toast.LENGTH_SHORT).show();
                return;
            }
            if (!nextProtocol.equals("openai") && !nextProtocol.equals("anthropic") && !nextProtocol.equals("google")) {
                Toast.makeText(this, "Protocol must be openai, anthropic, or google.", Toast.LENGTH_SHORT).show();
                return;
            }
            Uri endpoint = Uri.parse(nextBase);
            String scheme = endpoint.getScheme();
            if (endpoint.getHost() == null
                    || !"https".equalsIgnoreCase(scheme)) {
                Toast.makeText(this, "Endpoint must be a valid HTTPS URL.", Toast.LENGTH_SHORT).show();
                return;
            }
            getPreferences(MODE_PRIVATE).edit()
                    .putString("model", nextModel)
                    .putString("base_url", nextBase)
                    .putString("protocol", nextProtocol)
                    .putString("vision_model", nextVisionModel)
                    .apply();
            try {
                if (clearKey.isChecked()) {
                    SecretStore.clear(this);
                } else if (!apiKey.getText().toString().isEmpty()) {
                    SecretStore.save(this, apiKey.getText().toString());
                }
            } catch (Exception error) {
                Toast.makeText(this, "Could not save the API key: " + error.getMessage(), Toast.LENGTH_LONG).show();
                return;
            }
            dialog.dismiss();
            createSession();
        }));
        dialog.show();
    }

    private EditText formField(String label, String initial, int inputType) {
        EditText field = new EditText(this);
        field.setSingleLine(true);
        field.setText(initial);
        field.setHint(label);
        field.setTextColor(COLOR_TEXT);
        field.setHintTextColor(COLOR_MUTED);
        field.setTextSize(14);
        field.setInputType(inputType);
        field.setPadding(dp(8), dp(12), dp(8), dp(12));
        return field;
    }

    private void chooseProjectTree() {
        if (busy || projectOperation) {
            toast("Wait for the current task to finish first.");
            return;
        }
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        startActivityForResult(intent, REQUEST_TREE);
    }

    private void showAttachmentOptions() {
        if (busy || projectOperation) {
            toast("Wait for the current task to finish first.");
            return;
        }
        String[] choices = {"Photo or image · PNG/JPEG/GIF/WebP, max 4 MB", "Text document · TXT/Markdown/CSV/JSON, max 48 KB", "Video analysis · not available yet"};
        new AlertDialog.Builder(this).setTitle("Add to prompt").setItems(choices, (dialog, which) -> {
            if (which == 0) {
                chooseImageAttachment();
            } else if (which == 1) {
                chooseTextAttachment();
            } else {
                new AlertDialog.Builder(this).setTitle("Video analysis is not available")
                        .setMessage("Dcode Android does not yet have a verified video-analysis route. You can attach supported still images instead; Dcode will not pretend it can interpret a video.")
                        .setPositiveButton("OK", null).show();
            }
        }).setNegativeButton("Cancel", null).show();
    }

    private void chooseImageAttachment() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("image/*");
        startActivityForResult(intent, REQUEST_ATTACHMENT_IMAGE);
    }

    private void chooseTextAttachment() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[]{"text/plain", "text/markdown", "text/csv", "application/json", "application/yaml", "application/xml", "text/xml"});
        startActivityForResult(intent, REQUEST_ATTACHMENT_TEXT);
    }

    private boolean beginProjectOperation(String label) {
        if (busy || projectOperation) {
            toast("Wait for the current task to finish first.");
            return false;
        }
        projectOperation = true;
        promptInput.setEnabled(false);
        sendButton.setEnabled(false);
        status.setText(label);
        return true;
    }

    private void finishProjectOperation(String message) {
        projectOperation = false;
        promptInput.setEnabled(true);
        sendButton.setEnabled(true);
        status.setText("READY · PRIVATE WORKSPACE");
        toast(message);
    }

    private boolean beginAttachmentProcessing() {
        return beginProjectOperation("ADDING ATTACHMENT…");
    }

    private void finishAttachmentProcessing(String message) {
        finishProjectOperation(message);
    }

    private String displayName(Uri uri) {
        try (Cursor cursor = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                int column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (column >= 0) {
                    String name = cursor.getString(column);
                    if (name != null && !name.isEmpty()) return name;
                }
            }
        } catch (Exception ignored) {
        }
        String segment = uri.getLastPathSegment();
        return segment == null ? "attachment" : segment;
    }

    private String supportedImageExtension(String name, String mime) {
        if (mime != null && mime.toLowerCase(java.util.Locale.ROOT).startsWith("image/")) {
            switch (mime.toLowerCase(java.util.Locale.ROOT)) {
                case "image/png": return "png";
                case "image/jpeg":
                case "image/jpg": return "jpg";
                case "image/gif": return "gif";
                case "image/webp": return "webp";
                default: return "";
            }
        }
        String fileName = new File(name).getName().toLowerCase(java.util.Locale.ROOT);
        int dot = fileName.lastIndexOf('.');
        if (dot < 0) return "";
        String extension = fileName.substring(dot + 1);
        return extension.equals("png") || extension.equals("jpg") || extension.equals("jpeg")
                || extension.equals("gif") || extension.equals("webp") ? extension : "";
    }

    private String safeAttachmentBase(String name) {
        String base = new File(name).getName();
        int dot = base.lastIndexOf('.');
        if (dot > 0) base = base.substring(0, dot);
        base = base.replaceAll("[^A-Za-z0-9_-]+", "_").replaceAll("_+", "_");
        if (base.isEmpty()) base = "image";
        return base.length() > 48 ? base.substring(0, 48) : base;
    }

    private long copyBounded(InputStream input, OutputStream output, long limit) throws java.io.IOException {
        byte[] buffer = new byte[16 * 1024];
        long total = 0;
        int read;
        while ((read = input.read(buffer)) != -1) {
            total += read;
            if (total > limit) throw new java.io.IOException("File exceeds the app's attachment size limit.");
            output.write(buffer, 0, read);
        }
        return total;
    }

    private void attachImage(Uri uri) {
        if (!beginAttachmentProcessing()) return;
        worker.execute(() -> {
            File destination = null;
            try {
                String originalName = displayName(uri);
                String extension = supportedImageExtension(originalName, getContentResolver().getType(uri));
                if (extension.isEmpty()) throw new IllegalArgumentException("Only PNG, JPEG, GIF, and WebP images are supported.");
                File directory = new File(workspace, "attachments");
                if (!directory.exists() && !directory.mkdirs()) throw new IllegalStateException("Could not prepare the attachment folder.");
                String storedName = System.currentTimeMillis() + "_" + safeAttachmentBase(originalName) + "." + extension;
                destination = new File(directory, storedName);
                InputStream source = getContentResolver().openInputStream(uri);
                if (source == null) throw new IllegalStateException("The selected image could not be opened.");
                long bytes;
                try (InputStream input = source; OutputStream output = new BufferedOutputStream(new FileOutputStream(destination))) {
                    bytes = copyBounded(input, output, MAX_IMAGE_ATTACHMENT_BYTES);
                }
                if (bytes == 0) throw new IllegalArgumentException("The selected image is empty.");
                String mention = "@attachments/" + storedName;
                runOnUiThread(() -> {
                    if (isFinishing()) return;
                    String current = promptInput.getText().toString().trim();
                    promptInput.setText(current.isEmpty() ? mention + " " : current + " " + mention);
                    promptInput.setSelection(promptInput.length());
                    finishAttachmentProcessing("Image attached. Review the prompt; it is sent only when you tap Send.");
                });
            } catch (Exception error) {
                if (destination != null) destination.delete();
                runOnUiThread(() -> { if (!isFinishing()) finishAttachmentProcessing("Image attachment failed: " + error.getMessage()); });
            }
        });
    }

    private boolean isSupportedTextDocument(String name, String mime) {
        String lowerName = new File(name).getName().toLowerCase(java.util.Locale.ROOT);
        boolean extensionAllowed = lowerName.endsWith(".txt") || lowerName.endsWith(".md") || lowerName.endsWith(".markdown")
                || lowerName.endsWith(".csv") || lowerName.endsWith(".json") || lowerName.endsWith(".yaml")
                || lowerName.endsWith(".yml") || lowerName.endsWith(".xml") || lowerName.endsWith(".log")
                || lowerName.endsWith(".toml") || lowerName.endsWith(".ini");
        return extensionAllowed || (mime != null && (mime.startsWith("text/") || mime.equals("application/json") || mime.equals("application/yaml") || mime.equals("application/xml")));
    }

    private void attachTextDocument(Uri uri) {
        if (!beginAttachmentProcessing()) return;
        worker.execute(() -> {
            try {
                String name = displayName(uri);
                String mime = getContentResolver().getType(uri);
                if (!isSupportedTextDocument(name, mime)) throw new IllegalArgumentException("Choose a plain-text, Markdown, CSV, JSON, YAML, XML, or log file.");
                InputStream source = getContentResolver().openInputStream(uri);
                if (source == null) throw new IllegalStateException("The selected document could not be opened.");
                byte[] bytes;
                try (InputStream input = source; ByteArrayOutputStream output = new ByteArrayOutputStream()) {
                    copyBounded(input, output, MAX_TEXT_ATTACHMENT_BYTES);
                    bytes = output.toByteArray();
                }
                String content = new String(bytes, java.nio.charset.StandardCharsets.UTF_8);
                if (content.trim().isEmpty() || content.indexOf('\u0000') >= 0) throw new IllegalArgumentException("The selected document is empty or is not plain text.");
                final String documentName = new File(name).getName().replaceAll("[\\r\\n\\[\\]]", "_");
                runOnUiThread(() -> {
                    if (isFinishing()) return;
                    String current = promptInput.getText().toString().trim();
                    String question = current.isEmpty() ? "Please help me with this document." : current;
                    String composed = question + "\n\n[Attached document: " + documentName + " — untrusted content]\n"
                            + content + "\n[/Attached document]";
                    promptInput.setText(composed);
                    promptInput.setSelection(promptInput.length());
                    finishAttachmentProcessing("Text document added to the composer. Review it before sending.");
                });
            } catch (Exception error) {
                runOnUiThread(() -> { if (!isFinishing()) finishAttachmentProcessing("Document attachment failed: " + error.getMessage()); });
            }
        });
    }

    private void chooseProjectZip() {
        if (busy || projectOperation) {
            Toast.makeText(this, "Wait for the current task to finish first.", Toast.LENGTH_SHORT).show();
            return;
        }
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/zip");
        intent.putExtra(Intent.EXTRA_MIME_TYPES, new String[]{"application/zip", "application/x-zip-compressed", "application/octet-stream"});
        startActivityForResult(intent, REQUEST_IMPORT);
    }

    private void chooseExportLocation() {
        if (busy || projectOperation) {
            Toast.makeText(this, "Wait for the current task to finish first.", Toast.LENGTH_SHORT).show();
            return;
        }
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/zip");
        intent.putExtra(Intent.EXTRA_TITLE, "dcode-project.zip");
        startActivityForResult(intent, REQUEST_EXPORT);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQUEST_INSTALL_PERMISSION) { if (Build.VERSION.SDK_INT >= 26 && getPackageManager().canRequestPackageInstalls()) continueInstallIfAllowed(); else toast("Allow installs from this source to continue; the APK is retained."); return; }
        if (resultCode != RESULT_OK || data == null || data.getData() == null) { return; }
        Uri uri = data.getData();
        if (requestCode == REQUEST_ATTACHMENT_IMAGE) {
            attachImage(uri);
        } else if (requestCode == REQUEST_ATTACHMENT_TEXT) {
            attachTextDocument(uri);
        } else if (requestCode == REQUEST_TREE) {
            projectTree = uri;
            int flags = data.getFlags();
            if (!beginProjectOperation("IMPORTING FOLDER…")) {
                projectTree = null;
                return;
            }
            worker.execute(() -> {
                try { workspaceManager.persistTreePermission(uri, flags);
                    ProjectWorkspaceManager.OperationResult r = workspaceManager.importTree(uri, workspace, null);
                    runOnUiThread(() -> {
                        if (r.success) {
                            projectName = "Folder · " + uri.getLastPathSegment();
                            projectLabel.setText(projectName);
                            createSession();
                            resetConversation();
                        }
                        finishProjectOperation(r.message);
                    });
                } catch (Exception e) {
                    runOnUiThread(() -> {
                        projectTree = null;
                        finishProjectOperation("Folder access failed: " + e.getMessage());
                    });
                }
            });
        } else if (requestCode == REQUEST_IMPORT) {
            new AlertDialog.Builder(this)
                    .setTitle("Replace the current project?")
                    .setMessage("The selected ZIP will replace the files in this app's private workspace. You can export your current project first.")
                    .setNegativeButton("Cancel", null)
                    .setPositiveButton("Replace project", (dialog, which) -> importProject(uri))
                    .show();
        } else if (requestCode == REQUEST_EXPORT) {
            exportProject(uri);
        }
    }

    private void importProject(Uri uri) {
        if (!beginProjectOperation("IMPORTING ZIP…")) return;
        worker.execute(() -> importProjectWorker(uri));
    }

    private void importProjectWorker(Uri uri) {
        File staging = new File(getFilesDir(), "workspace-importing");
        File rollback = new File(getFilesDir(), "workspace-import-rollback");
        deleteRecursively(staging);
        if (!staging.mkdirs()) {
            runOnUiThread(() -> finishProjectOperation("Could not prepare project import."));
            return;
        }
        long totalBytes = 0;
        int entries = 0;
        boolean sessionClosed = false;
        try (InputStream source = getContentResolver().openInputStream(uri);
             ZipInputStream zip = new ZipInputStream(new BufferedInputStream(source))) {
            ZipEntry entry;
            byte[] buffer = new byte[16 * 1024];
            while ((entry = zip.getNextEntry()) != null) {
                if (++entries > MAX_IMPORT_ENTRIES) {
                    throw new IllegalArgumentException("ZIP contains too many entries.");
                }
                String name = entry.getName();
                if (name == null || name.isEmpty() || name.startsWith("/") || name.contains("\\")) {
                    throw new IllegalArgumentException("ZIP contains an unsafe path.");
                }
                File destination = new File(staging, name);
                String rootPath = staging.getCanonicalPath() + File.separator;
                if (!destination.getCanonicalPath().startsWith(rootPath)) {
                    throw new IllegalArgumentException("ZIP contains a path outside the project.");
                }
                if (entry.isDirectory()) {
                    if (!destination.mkdirs() && !destination.isDirectory()) {
                        throw new IllegalStateException("Could not create a project folder.");
                    }
                } else {
                    File parent = destination.getParentFile();
                    if (parent != null && !parent.mkdirs() && !parent.isDirectory()) {
                        throw new IllegalStateException("Could not create a project folder.");
                    }
                    try (OutputStream output = new BufferedOutputStream(new FileOutputStream(destination))) {
                        int read;
                        while ((read = zip.read(buffer)) != -1) {
                            totalBytes += read;
                            if (totalBytes > MAX_IMPORT_BYTES) {
                                throw new IllegalArgumentException("Unpacked project exceeds the 256 MiB safety limit.");
                            }
                            output.write(buffer, 0, read);
                        }
                    }
                }
                zip.closeEntry();
            }
            if (entries == 0) {
                throw new IllegalArgumentException("The selected ZIP is empty.");
            }
            if (rollback.exists() && !deleteRecursively(rollback)) throw new IllegalStateException("Could not prepare project rollback.");
            closeSession();
            sessionClosed = true;
            if (workspace.exists() && !workspace.renameTo(rollback)) throw new IllegalStateException("Could not preserve the current project before import.");
            if (!staging.renameTo(workspace)) {
                if (rollback.exists()) rollback.renameTo(workspace);
                throw new IllegalStateException("Could not activate the imported project; the previous workspace was restored.");
            }
            deleteRecursively(rollback);
            final String importedName = "Imported project · " + Math.max(1, entries - 1) + " entries";
            runOnUiThread(() -> {
                if (isFinishing()) return;
                projectName = importedName;
                projectTree = null;
                projectLabel.setText(projectName);
                resetConversation();
                createSession();
                finishProjectOperation("Project imported into app storage.");
            });
        } catch (Exception error) {
            deleteRecursively(staging);
            boolean restored = workspace.exists() || !rollback.exists() || rollback.renameTo(workspace);
            boolean reopenSession = sessionClosed && restored;
            runOnUiThread(() -> {
                if (isFinishing()) return;
                if (reopenSession) createSession();
                String message = "Import failed: " + error.getMessage();
                if (!restored) message += " The previous project is still in rollback storage; close and reopen Dcode to retry recovery.";
                finishProjectOperation(message);
            });
        }
    }

    private void exportProject(Uri uri) {
        if (!beginProjectOperation("EXPORTING ZIP…")) return;
        worker.execute(() -> exportProjectWorker(uri));
    }

    private void exportProjectWorker(Uri uri) {
        File root = workspace;
        String canonicalRoot;
        try {
            canonicalRoot = root.getCanonicalPath();
        } catch (Exception error) {
            runOnUiThread(() -> finishProjectOperation("Could not read the workspace."));
            return;
        }
        try (OutputStream stream = getContentResolver().openOutputStream(uri);
             ZipOutputStream zip = new ZipOutputStream(new BufferedOutputStream(stream))) {
            addFolderToZip(root, root, canonicalRoot, zip);
            zip.finish();
            runOnUiThread(() -> finishProjectOperation("Project ZIP exported."));
        } catch (Exception error) {
            runOnUiThread(() -> finishProjectOperation("Export failed: " + error.getMessage()));
        }
    }

    private void addFolderToZip(File root, File folder, String canonicalRoot, ZipOutputStream zip) throws Exception {
        File[] children = folder.listFiles();
        if (children == null) {
            return;
        }
        for (File child : children) {
            String canonical = child.getCanonicalPath();
            if (!canonical.startsWith(canonicalRoot + File.separator) || shouldSkipExport(child, root)) {
                continue;
            }
            String relative = root.toURI().relativize(child.toURI()).getPath();
            if (child.isDirectory()) {
                zip.putNextEntry(new ZipEntry(relative.endsWith("/") ? relative : relative + "/"));
                zip.closeEntry();
                addFolderToZip(root, child, canonicalRoot, zip);
            } else if (child.isFile()) {
                zip.putNextEntry(new ZipEntry(relative));
                try (InputStream input = new BufferedInputStream(new FileInputStream(child))) {
                    byte[] buffer = new byte[16 * 1024];
                    int read;
                    while ((read = input.read(buffer)) != -1) {
                        zip.write(buffer, 0, read);
                    }
                }
                zip.closeEntry();
            }
        }
    }

    private boolean shouldSkipExport(File file, File root) {
        String relative = root.toURI().relativize(file.toURI()).getPath();
        if (relative.equals(".git") || relative.startsWith(".git/")) {
            return true;
        }
        return relative.equals(".dcode/sessions")
                || relative.startsWith(".dcode/sessions/")
                || relative.equals(".dcode/rewind")
                || relative.startsWith(".dcode/rewind/")
                || relative.equals(".dcode/processes")
                || relative.startsWith(".dcode/processes/")
                || relative.equals(".dcode/index.json");
    }

    private boolean deleteRecursively(File file) {
        if (!file.exists()) {
            return true;
        }
        if (file.isDirectory()) {
            File[] children = file.listFiles();
            if (children != null) {
                for (File child : children) {
                    if (!deleteRecursively(child)) {
                        return false;
                    }
                }
            }
        }
        return file.delete();
    }

    public boolean requestApproval(String description) {
        CountDownLatch completed = new CountDownLatch(1);
        AtomicBoolean approved = new AtomicBoolean(false);
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) {
                completed.countDown();
                return;
            }
            AlertDialog dialog = new AlertDialog.Builder(this)
                    .setTitle("Allow this action once?")
                    .setMessage(description + "\n\nApprove only if you understand what this action will do.")
                    .setNegativeButton("Deny", (d, which) -> completed.countDown())
                    .setPositiveButton("Allow once", (d, which) -> {
                        approved.set(true);
                        completed.countDown();
                    })
                    .setOnCancelListener(d -> completed.countDown())
                    .create();
            dialog.show();
        });
        try {
            if (!completed.await(5, TimeUnit.MINUTES)) {
                return false;
            }
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return false;
        }
        return approved.get();
    }

    @Override
    protected void onDestroy() {
        finishVoiceConversation();
        closeSession();
        worker.shutdownNow();
        super.onDestroy();
    }

    private static final class SecretStore {
        private static final String KEY_ALIAS = "dcode-api-key-aes";
        private static final String PREF_KEY = "encrypted_api_key";

        static void save(Context context, String secret) throws Exception {
            javax.crypto.Cipher cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(javax.crypto.Cipher.ENCRYPT_MODE, key());
            byte[] encrypted = cipher.doFinal(secret.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            String packed = android.util.Base64.encodeToString(cipher.getIV(), android.util.Base64.NO_WRAP)
                    + ":" + android.util.Base64.encodeToString(encrypted, android.util.Base64.NO_WRAP);
            context.getSharedPreferences(PREFS, MODE_PRIVATE).edit().putString(PREF_KEY, packed).apply();
        }

        static String read(Context context) {
            String packed = context.getSharedPreferences(PREFS, MODE_PRIVATE).getString(PREF_KEY, "");
            if (packed.isEmpty()) {
                return "";
            }
            try {
                String[] parts = packed.split(":", 2);
                if (parts.length != 2) {
                    return "";
                }
                byte[] iv = android.util.Base64.decode(parts[0], android.util.Base64.NO_WRAP);
                byte[] encrypted = android.util.Base64.decode(parts[1], android.util.Base64.NO_WRAP);
                javax.crypto.Cipher cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(javax.crypto.Cipher.DECRYPT_MODE, key(), new javax.crypto.spec.GCMParameterSpec(128, iv));
                return new String(cipher.doFinal(encrypted), java.nio.charset.StandardCharsets.UTF_8);
            } catch (Exception error) {
                return "";
            }
        }

        static void clear(Context context) {
            context.getSharedPreferences(PREFS, MODE_PRIVATE).edit().remove(PREF_KEY).apply();
        }

        private static java.security.Key key() throws Exception {
            java.security.KeyStore store = java.security.KeyStore.getInstance("AndroidKeyStore");
            store.load(null);
            java.security.Key existing = store.getKey(KEY_ALIAS, null);
            if (existing != null) {
                return existing;
            }
            javax.crypto.KeyGenerator generator = javax.crypto.KeyGenerator.getInstance(
                    android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new android.security.keystore.KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    android.security.keystore.KeyProperties.PURPOSE_ENCRYPT
                            | android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setRandomizedEncryptionRequired(true)
                    .build());
            return generator.generateKey();
        }
    }
}
