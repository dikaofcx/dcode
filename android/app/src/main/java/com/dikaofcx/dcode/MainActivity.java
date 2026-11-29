package com.dikaofcx.dcode;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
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
    private static final int COLOR_BG = Color.rgb(11, 14, 18);
    private static final int COLOR_SURFACE = Color.rgb(20, 25, 31);
    private static final int COLOR_SURFACE_2 = Color.rgb(29, 35, 43);
    private static final int COLOR_TEXT = Color.rgb(236, 239, 232);
    private static final int COLOR_MUTED = Color.rgb(149, 160, 169);
    private static final int COLOR_ACCENT = Color.rgb(182, 243, 106);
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
    private File workspace;
    private long sessionId;
    private String projectName = "On-device project";
    private boolean busy;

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
        if (!workspace.exists()) {
            workspace.mkdirs();
        }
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
        TextView mark = text("D", 23, COLOR_BG, true);
        mark.setGravity(Gravity.CENTER);
        mark.setBackground(round(COLOR_ACCENT, 14));
        header.addView(mark, new LinearLayout.LayoutParams(dp(46), dp(46)));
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

        TextView intro = text("Build, explore, and change code with your AI agent.", 13, COLOR_MUTED, false);
        intro.setPadding(0, dp(8), 0, dp(12));
        root.addView(intro);

        LinearLayout actions = new LinearLayout(this);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        TextView projectButton = actionButton("PROJECT", COLOR_SURFACE_2, COLOR_TEXT);
        projectButton.setOnClickListener(v -> chooseProjectZip());
        TextView settingsButton = actionButton("SETTINGS", COLOR_SURFACE_2, COLOR_TEXT);
        settingsButton.setOnClickListener(v -> showSettings());
        TextView exportButton = actionButton("EXPORT ZIP", COLOR_SURFACE_2, COLOR_TEXT);
        exportButton.setOnClickListener(v -> chooseExportLocation());
        actions.addView(projectButton, new LinearLayout.LayoutParams(0, dp(42), 1));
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
        promptInput.setHint("Ask dcode to work on your project…");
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
        composer.addView(promptInput, new LinearLayout.LayoutParams(0, -2, 1));
        sendButton = text("SEND", 12, COLOR_BG, true);
        sendButton.setGravity(Gravity.CENTER);
        sendButton.setBackground(round(COLOR_ACCENT, 14));
        sendButton.setOnClickListener(v -> sendPrompt());
        composer.addView(sendButton, new LinearLayout.LayoutParams(dp(68), dp(44)));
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
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, dp(42), 1);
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
            String apiKey = SecretStore.read(this);
            sessionId = DcodeBridge.nativeCreateSession(
                    workspace.getAbsolutePath(), model, baseUrl, apiKey, this);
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
        if (busy) {
            return;
        }
        String prompt = promptInput.getText().toString().trim();
        if (prompt.isEmpty()) {
            return;
        }
        if (sessionId == 0) {
            Toast.makeText(this, "The dcode engine is not ready. Check the app build.", Toast.LENGTH_LONG).show();
            return;
        }
        if (SecretStore.read(this).isEmpty()) {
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
                promptInput.requestFocus();
                ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE))
                        .showSoftInput(promptInput, InputMethodManager.SHOW_IMPLICIT);
            });
        });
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

    private void showSettings() {
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(dp(22), dp(8), dp(22), dp(4));
        EditText model = formField("Model", getPreferences(MODE_PRIVATE).getString("model", "gpt-4o-mini"), InputType.TYPE_CLASS_TEXT);
        EditText baseUrl = formField("OpenAI-compatible HTTPS API base URL", getPreferences(MODE_PRIVATE).getString("base_url", "https://api.openai.com/v1"), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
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
        TextView note = text("This preview supports OpenAI-compatible endpoints. Requests and project context are sent to that provider when you submit a prompt.", 12, COLOR_MUTED, false);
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
            if (nextModel.isEmpty() || nextBase.isEmpty()) {
                Toast.makeText(this, "Model and endpoint are required.", Toast.LENGTH_SHORT).show();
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

    private void chooseProjectZip() {
        if (busy) {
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
        if (busy) {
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
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            return;
        }
        Uri uri = data.getData();
        if (requestCode == REQUEST_IMPORT) {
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
        File staging = new File(getFilesDir(), "workspace-importing");
        deleteRecursively(staging);
        if (!staging.mkdirs()) {
            Toast.makeText(this, "Could not prepare project import.", Toast.LENGTH_LONG).show();
            return;
        }
        long totalBytes = 0;
        int entries = 0;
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
            if (!deleteRecursively(workspace)) {
                throw new IllegalStateException("Could not replace the current project.");
            }
            if (!staging.renameTo(workspace)) {
                throw new IllegalStateException("Could not activate the imported project.");
            }
            projectName = "Imported project · " + Math.max(1, entries - 1) + " entries";
            projectLabel.setText(projectName);
            Toast.makeText(this, "Project imported into app storage.", Toast.LENGTH_LONG).show();
            closeSession();
            createSession();
            if (messages.getChildCount() == 0) {
                messages.addView(emptyState);
            }
        } catch (Exception error) {
            deleteRecursively(staging);
            Toast.makeText(this, "Import failed: " + error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void exportProject(Uri uri) {
        File root = workspace;
        String canonicalRoot;
        try {
            canonicalRoot = root.getCanonicalPath();
        } catch (Exception error) {
            Toast.makeText(this, "Could not read the workspace.", Toast.LENGTH_LONG).show();
            return;
        }
        try (OutputStream stream = getContentResolver().openOutputStream(uri);
             ZipOutputStream zip = new ZipOutputStream(new BufferedOutputStream(stream))) {
            addFolderToZip(root, root, canonicalRoot, zip);
            zip.finish();
            Toast.makeText(this, "Project ZIP exported.", Toast.LENGTH_LONG).show();
        } catch (Exception error) {
            Toast.makeText(this, "Export failed: " + error.getMessage(), Toast.LENGTH_LONG).show();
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
