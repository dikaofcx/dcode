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
import android.animation.ObjectAnimator;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.util.AttributeSet;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowInsets;
import android.database.Cursor;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.content.Context;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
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
    private static final String PREF_PROJECT_TREE_URI = "project_tree_uri";
    private static final String PREF_PROJECT_TREE_NAME = "project_tree_name";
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
    private LinearLayout appShell;
    private LinearLayout root;
    private FrameLayout pageHost;
    private LinearLayout bottomNavigation;
    private LinearLayout pageContent;
    private TextView[] navigationItems;
    private LinearLayout messages;
    private LinearLayout emptyState;
    private TextView status;
    private TextView projectLabel;
    private TextView privacyNote;
    private EditText promptInput;
    private TextView sendButton;
    private TextView voiceButton;
    private File workspace;
    private long sessionId;
    private String projectName = "On-device project";
    private boolean busy;
    private boolean projectOperation;
    private Uri projectTree;
    private Uri pendingProjectTree;
    private int pendingProjectTreeFlags;
    private Uri pendingProjectZip;
    private String projectRestoreMessage = "";
    private TextView projectPageStatus;
    private TextView serverResult;
    private EditText serverPasswordInput;
    private EditText serverPortInput;
    private AlertDialog updateProgressDialog;
    private TextView updateProgressSubtitle;
    private TextView updateProgressDots;
    private ProgressBar updateProgressBar;
    private ObjectAnimator updateDotsAnimator;
    private final Handler updateProgressHandler = new Handler(Looper.getMainLooper());
    private Runnable updateProgressPoller;
    private boolean updateOperationActive;
    private String currentPage = "chat";
    private String previousPage = "chat";
    // Activity's base Context is not attached during field initialization.
    private ProjectWorkspaceManager workspaceManager;
    private LocalVoiceChat localVoiceChat;
    private AlertDialog voiceDialog;
    private TextView voiceStatus;
    private boolean voiceModeActive;
    private boolean speakNextResponse;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        workspaceManager = new ProjectWorkspaceManager(this);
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
        restoreProjectTree();
        buildUi();
        createSession();
    }

    @Override
    public void onBackPressed() {
        if (!"chat".equals(currentPage)) {
            if ("voice".equals(currentPage)) finishVoiceConversation();
            navigateBack();
            return;
        }
        super.onBackPressed();
    }

    private void restoreProjectTree() {
        android.content.SharedPreferences preferences = getPreferences(MODE_PRIVATE);
        String saved = preferences.getString(PREF_PROJECT_TREE_URI, "");
        if (saved == null || saved.isEmpty()) return;
        Uri restored = Uri.parse(saved);
        if (workspaceManager.hasReadWriteTreePermission(restored)) {
            projectTree = restored;
            projectName = preferences.getString(PREF_PROJECT_TREE_NAME, "");
            if (projectName == null || projectName.isEmpty()) {
                projectName = "Folder · " + folderDisplayName(restored);
            }
        } else {
            projectTree = null;
            projectRestoreMessage = "Android no longer grants access to the previously connected folder. Choose it again to reconnect; the app's local working copy is preserved.";
            preferences.edit().remove(PREF_PROJECT_TREE_URI).remove(PREF_PROJECT_TREE_NAME).apply();
        }
    }

    private String folderDisplayName(Uri tree) {
        if (tree == null) return "selected folder";
        try {
            String documentId = android.provider.DocumentsContract.getTreeDocumentId(tree);
            Uri document = android.provider.DocumentsContract.buildDocumentUriUsingTree(tree, documentId);
            try (Cursor cursor = getContentResolver().query(document,
                    new String[]{android.provider.DocumentsContract.Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
                if (cursor != null && cursor.moveToFirst()) {
                    String label = cursor.getString(0);
                    if (label != null && !label.trim().isEmpty()) return label;
                }
            }
            if (documentId != null && !documentId.isEmpty()) {
                int separator = documentId.lastIndexOf('/');
                String tail = separator >= 0 ? documentId.substring(separator + 1) : documentId;
                int colon = tail.lastIndexOf(':');
                if (colon >= 0) tail = tail.substring(colon + 1);
                if (!tail.isEmpty()) return tail;
            }
        } catch (Exception ignored) {
        }
        return "selected folder";
    }

    private void buildUi() {
        getWindow().setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(COLOR_BG);
        root.setClipToPadding(false);
        root.setPadding(dp(16), dp(8), dp(16), dp(8));

        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView menu = text("☰", 22, COLOR_TEXT, false);
        menu.setGravity(Gravity.CENTER);
        menu.setBackground(round(COLOR_SURFACE_2, 26));
        menu.setContentDescription("Open Dcode menu");
        menu.setOnClickListener(v -> showSidebar());
        header.addView(menu, new LinearLayout.LayoutParams(dp(46), dp(46)));
        LinearLayout identity = new LinearLayout(this);
        identity.setOrientation(LinearLayout.VERTICAL);
        identity.setGravity(Gravity.CENTER_VERTICAL);
        identity.setPadding(dp(14), 0, dp(8), 0);
        TextView title = text("Dcode", 18, COLOR_TEXT, true);
        identity.addView(title);
        projectLabel = text(projectName, 11, COLOR_MUTED, false);
        projectLabel.setSingleLine(true);
        projectLabel.setEllipsize(android.text.TextUtils.TruncateAt.END);
        projectLabel.setContentDescription("Open project page. " + projectName);
        projectLabel.setOnClickListener(v -> navigateToPage("project"));
        identity.addView(projectLabel);
        header.addView(identity, new LinearLayout.LayoutParams(0, -2, 1));
        TextView newChat = text("+", 27, COLOR_TEXT, false);
        newChat.setGravity(Gravity.CENTER);
        newChat.setBackground(round(COLOR_SURFACE_2, 26));
        newChat.setContentDescription("Start a new chat");
        newChat.setOnClickListener(v -> {
            createSession();
            resetConversation();
            renderPage("chat");
        });
        header.addView(newChat, new LinearLayout.LayoutParams(dp(46), dp(46)));
        root.addView(header, new LinearLayout.LayoutParams(-1, -2));

        status = text("READY · PRIVATE WORKSPACE", 10, COLOR_ACCENT, true);
        status.setMaxLines(1);
        status.setEllipsize(android.text.TextUtils.TruncateAt.END);
        status.setPadding(dp(4), dp(6), dp(4), dp(4));
        root.addView(status, new LinearLayout.LayoutParams(-1, -2));

        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        messages = new LinearLayout(this);
        messages.setOrientation(LinearLayout.VERTICAL);
        messages.setGravity(Gravity.BOTTOM);
        messages.setPadding(0, dp(6), 0, dp(10));
        emptyState = buildEmptyState();
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
        scroll.addView(messages, new ScrollView.LayoutParams(-1, -2));
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));

        LinearLayout composer = new LinearLayout(this);
        composer.setOrientation(LinearLayout.HORIZONTAL);
        composer.setGravity(Gravity.CENTER_VERTICAL);
        composer.setPadding(dp(6), dp(4), dp(6), dp(4));
        composer.setBackground(round(COLOR_SURFACE_2, 28));
        promptInput = new EditText(this);
        promptInput.setTextColor(COLOR_TEXT);
        promptInput.setHintTextColor(COLOR_MUTED);
        promptInput.setHint("Ask Dcode…");
        promptInput.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        promptInput.setPadding(dp(10), dp(10), dp(6), dp(10));
        promptInput.setMinHeight(dp(48));
        promptInput.setBackgroundColor(Color.TRANSPARENT);
        promptInput.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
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
        TextView attachButton = text("+", 28, COLOR_TEXT, false);
        attachButton.setGravity(Gravity.CENTER);
        attachButton.setContentDescription("Attach an image or text document");
        attachButton.setBackgroundColor(Color.TRANSPARENT);
        attachButton.setOnClickListener(v -> showAttachmentOptions());
        composer.addView(attachButton, new LinearLayout.LayoutParams(dp(46), dp(48)));
        composer.addView(promptInput, new LinearLayout.LayoutParams(0, -2, 1));

        voiceButton = text("", 16, COLOR_TEXT, false);
        voiceButton.setGravity(Gravity.CENTER);
        voiceButton.setBackgroundColor(Color.TRANSPARENT);
        android.graphics.drawable.Drawable microphone = getDrawable(R.drawable.ic_mic);
        if (microphone != null) {
            microphone = microphone.mutate();
            microphone.setTint(COLOR_TEXT);
            voiceButton.setCompoundDrawables(null, microphone, null, null);
        }
        voiceButton.setContentDescription("Start local voice conversation");
        voiceButton.setOnClickListener(v -> startVoiceConversation());
        composer.addView(voiceButton, new LinearLayout.LayoutParams(dp(46), dp(48)));

        sendButton = text("↑", 25, COLOR_BG, true);
        sendButton.setGravity(Gravity.CENTER);
        sendButton.setBackground(round(COLOR_ACCENT, 26));
        sendButton.setContentDescription("Send message");
        sendButton.setOnClickListener(v -> sendPrompt());
        composer.addView(sendButton, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout.LayoutParams composerParams = new LinearLayout.LayoutParams(-1, -2);
        composerParams.topMargin = dp(8);
        root.addView(composer, composerParams);

        appShell = new LinearLayout(this);
        appShell.setOrientation(LinearLayout.VERTICAL);
        appShell.setBackgroundColor(COLOR_BG);
        appShell.setClipToPadding(false);
        pageHost = new FrameLayout(this);
        pageHost.addView(root, new FrameLayout.LayoutParams(-1, -1));
        appShell.addView(pageHost, new LinearLayout.LayoutParams(-1, 0, 1));
        bottomNavigation = createBottomNavigation();
        appShell.addView(bottomNavigation, new LinearLayout.LayoutParams(-1, -2));
        appShell.setOnApplyWindowInsetsListener((view, insets) -> {
            int left = 0;
            int top = 0;
            int right = 0;
            int bottom = 0;
            boolean keyboardVisible = false;
            if (Build.VERSION.SDK_INT >= 30) {
                int safeTypes = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout();
                android.graphics.Insets safe = insets.getInsets(safeTypes);
                android.graphics.Insets ime = insets.getInsets(WindowInsets.Type.ime());
                left = safe.left;
                top = safe.top;
                right = safe.right;
                bottom = Math.max(safe.bottom, ime.bottom);
                keyboardVisible = insets.isVisible(WindowInsets.Type.ime());
            } else {
                left = insets.getSystemWindowInsetLeft();
                top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight();
                bottom = insets.getSystemWindowInsetBottom();
            }
            appShell.setPadding(left, top, right, bottom);
            if (bottomNavigation != null && Build.VERSION.SDK_INT >= 30) {
                bottomNavigation.setVisibility(keyboardVisible ? View.GONE : View.VISIBLE);
            }
            if (privacyNote != null && Build.VERSION.SDK_INT >= 30) {
                privacyNote.setVisibility(keyboardVisible ? View.GONE : View.VISIBLE);
            }
            return insets;
        });
        setContentView(appShell);
        appShell.requestApplyInsets();
        updateNavigationSelection();
    }

    private LinearLayout buildEmptyState() {
        LinearLayout suggestions = new LinearLayout(this);
        suggestions.setOrientation(LinearLayout.VERTICAL);
        TextView heading = text("Start with", 13, COLOR_MUTED, true);
        heading.setPadding(dp(4), 0, 0, dp(8));
        suggestions.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        addStarterAction(suggestions, "✧", "Explore this project", "Explain this project and its main files.");
        addStarterAction(suggestions, "＋", "Plan a feature", "Help me plan a useful feature for this project.");
        addStarterAction(suggestions, "⌁", "Fix a bug", "Help me investigate and fix a bug in this project.");
        return suggestions;
    }

    private void addStarterAction(LinearLayout parent, String symbol, String title, String prompt) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(10), dp(3), dp(10), dp(3));
        row.setBackground(round(COLOR_BG, 18));
        row.setContentDescription(title + ". Fill the composer with a suggested prompt.");
        TextView icon = text(symbol, 21, COLOR_MUTED, true);
        icon.setGravity(Gravity.CENTER);
        row.addView(icon, new LinearLayout.LayoutParams(dp(42), dp(44)));
        TextView label = text(title, 15, COLOR_TEXT, true);
        label.setPadding(dp(10), 0, dp(4), 0);
        row.addView(label, new LinearLayout.LayoutParams(0, -2, 1));
        row.setOnClickListener(v -> {
            promptInput.setText(prompt);
            promptInput.setSelection(promptInput.length());
            promptInput.requestFocus();
            InputMethodManager input = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            input.showSoftInput(promptInput, InputMethodManager.SHOW_IMPLICIT);
        });
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(3);
        parent.addView(row, params);
    }

    private LinearLayout createBottomNavigation() {
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(8), dp(4), dp(8), dp(4));
        bar.setBackgroundColor(COLOR_SURFACE);
        String[] labels = {"Chat", "Project", "More"};
        String[] routes = {"chat", "project", "more"};
        navigationItems = new TextView[labels.length];
        for (int i = 0; i < labels.length; i++) {
            final String route = routes[i];
            TextView item = text(labels[i], 12, COLOR_MUTED, true);
            item.setGravity(Gravity.CENTER);
            item.setMinHeight(dp(48));
            item.setPadding(dp(8), dp(8), dp(8), dp(8));
            item.setContentDescription("Open " + labels[i] + " page");
            item.setOnClickListener(v -> navigateToPage(route));
            navigationItems[i] = item;
            bar.addView(item, new LinearLayout.LayoutParams(0, -2, 1));
        }
        return bar;
    }

    private void updateNavigationSelection() {
        if (navigationItems == null) return;
        int selected = ("chat".equals(currentPage) || "attachments".equals(currentPage) || "voice".equals(currentPage))
                ? 0 : "project".equals(currentPage) ? 1 : 2;
        for (int i = 0; i < navigationItems.length; i++) {
            navigationItems[i].setTextColor(i == selected ? COLOR_ACCENT : COLOR_MUTED);
            navigationItems[i].setBackground(round(i == selected ? COLOR_SURFACE_2 : COLOR_SURFACE, 16));
        }
    }

    private void navigateToPage(String page) {
        if (!page.equals(currentPage)) previousPage = currentPage;
        if (promptInput != null && promptInput.hasFocus()) {
            InputMethodManager input = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            input.hideSoftInputFromWindow(promptInput.getWindowToken(), 0);
        }
        renderPage(page);
    }

    private void navigateBack() {
        String target = previousPage;
        previousPage = "chat";
        renderPage(target == null || target.equals(currentPage) ? "chat" : target);
    }

    private void renderPage(String page) {
        if (pageHost == null) return;
        View screen;
        switch (page) {
            case "project": screen = buildProjectPage(); break;
            case "more": screen = buildMorePage(); break;
            case "settings": screen = buildSettingsPage(); break;
            case "sessions": screen = buildSessionsPage(); break;
            case "server": screen = buildServerPage(); break;
            case "attachments": screen = buildAttachmentPage(); break;
            case "voice": screen = buildVoicePage(); break;
            default: page = "chat"; screen = root; break;
        }
        pageHost.removeAllViews();
        pageHost.addView(screen, new FrameLayout.LayoutParams(-1, -1));
        currentPage = page;
        updateNavigationSelection();
    }

    private LinearLayout createPageShell(String title) {
        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setBackgroundColor(COLOR_BG);
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(8), dp(4), dp(16), dp(4));
        TextView back = text("‹", 32, COLOR_ACCENT, false);
        back.setGravity(Gravity.CENTER);
        back.setMinWidth(dp(48));
        back.setMinHeight(dp(48));
        back.setContentDescription("Back");
        back.setOnClickListener(v -> navigateBack());
        header.addView(back, new LinearLayout.LayoutParams(-2, -2));
        TextView heading = text(title, 21, COLOR_TEXT, true);
        heading.setPadding(dp(8), 0, 0, 0);
        header.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        page.addView(header, new LinearLayout.LayoutParams(-1, -2));

        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        pageContent = new LinearLayout(this);
        pageContent.setOrientation(LinearLayout.VERTICAL);
        pageContent.setPadding(dp(18), dp(12), dp(18), dp(20));
        scroll.addView(pageContent, new ScrollView.LayoutParams(-1, -2));
        page.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        return page;
    }

    private TextView addPageButton(LinearLayout content, String label, Runnable action) {
        TextView button = actionButton(label, COLOR_SURFACE_2, COLOR_TEXT);
        button.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(10);
        content.addView(button, params);
        if (action != null) button.setOnClickListener(v -> action.run());
        return button;
    }

    private TextView addPageNote(LinearLayout content, String message) {
        TextView note = text(message, 13, COLOR_MUTED, false);
        note.setPadding(dp(16), dp(14), dp(16), dp(14));
        note.setBackground(round(COLOR_SURFACE, 18));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(14);
        content.addView(note, params);
        return note;
    }

    private LinearLayout buildProjectPage() {
        LinearLayout page = createPageShell("Project");
        LinearLayout content = pageContent;
        TextView name = text(projectName, 19, COLOR_TEXT, true);
        name.setPadding(dp(2), dp(4), dp(2), dp(8));
        name.setMaxLines(3);
        name.setEllipsize(android.text.TextUtils.TruncateAt.END);
        content.addView(name, new LinearLayout.LayoutParams(-1, -2));
        boolean linked = projectTree != null;
        String rootDescription = "Rust engine working directory:\n" + workspace.getAbsolutePath()
                + "\n\nThe engine edits this app-private working copy. A selected Android folder is imported here, then explicit sync writes changed/new files back through Android's document provider.";
        addPageNote(content, rootDescription);
        if (!projectRestoreMessage.isEmpty()) addPageNote(content, projectRestoreMessage);
        projectPageStatus = text(pendingProjectTree != null || pendingProjectZip != null
                ? "Selection pending. Confirm below to make it active."
                : linked ? "Folder connected · this working copy is the active Rust project." : "No external folder connected · this app workspace is active.",
                12, COLOR_ACCENT, true);
        projectPageStatus.setPadding(dp(2), dp(6), dp(2), dp(12));
        content.addView(projectPageStatus, new LinearLayout.LayoutParams(-1, -2));

        if (pendingProjectTree != null) {
            String pendingName = folderDisplayName(pendingProjectTree);
            addPageNote(content, "Selected folder: " + pendingName + "\nImporting it replaces the active working copy. Unsynced edits in the current copy may be lost.");
            addPageButton(content, "Import & use this folder", this::activatePendingProjectTree);
            addPageButton(content, "Cancel folder selection", () -> {
                pendingProjectTree = null;
                pendingProjectTreeFlags = 0;
                renderPage("project");
            });
        }
        if (pendingProjectZip != null) {
            addPageNote(content, "The selected ZIP will replace the active working copy. Export any changes you want to keep first.");
            addPageButton(content, "Replace project with selected ZIP", () -> {
                importProject(pendingProjectZip);
            });
            addPageButton(content, "Cancel ZIP import", () -> {
                pendingProjectZip = null;
                renderPage("project");
            });
        }

        addPageButton(content, "Choose or change folder…", this::chooseProjectTree);
        addPageButton(content, "Import project ZIP…", this::chooseProjectZip);
        TextView sync = addPageButton(content, linked ? "Sync changes to connected folder" : "Sync to folder (choose a folder first)", linked ? this::syncBack : null);
        if (!linked) {
            sync.setEnabled(false);
            sync.setAlpha(0.55f);
        }
        addPageButton(content, "Export project ZIP…", this::chooseExportLocation);
        addPageNote(content, "Sync is explicit: it checks for outside edits and stops on conflicts. It copies changed or new files and does not delete files from the selected folder.");
        return page;
    }

    private LinearLayout buildMorePage() {
        LinearLayout page = createPageShell("More");
        LinearLayout content = pageContent;
        addPageNote(content, "Choose a destination. Project files, provider settings, sessions, and server controls live on their own pages.");
        addPageButton(content, "Provider settings", this::showSettings);
        addPageButton(content, "Saved sessions", this::showSessions);
        addPageButton(content, "Server & tunnel", this::showServer);
        addPageButton(content, "Attachments", () -> navigateToPage("attachments"));
        addPageButton(content, "Accessibility actions", this::accessibilityMenu);
        addPageButton(content, "Check for updates", this::checkUpdate);
        return page;
    }

    private LinearLayout buildAttachmentPage() {
        LinearLayout page = createPageShell("Attachments");
        LinearLayout content = pageContent;
        addPageNote(content, "Choose a file to add it to the composer. Nothing is uploaded until you send the prompt.");
        addPageButton(content, "Photo or image · PNG/JPEG/GIF/WebP · max 4 MB", this::chooseImageAttachment);
        addPageButton(content, "Text document · TXT/Markdown/CSV/JSON · max 48 KB", this::chooseTextAttachment);
        addPageNote(content, "Video analysis is not available in this Android preview. Dcode will not treat a video as if it can interpret it.");
        return page;
    }

    private LinearLayout buildVoicePage() {
        LinearLayout page = createPageShell("Local voice");
        LinearLayout content = pageContent;
        addPageNote(content, "Speech recognition stays on-device. Only the recognized text is sent to your configured model, and the microphone starts only when you tap Listen.");
        if (voiceStatus == null) voiceStatus = text("Ready when you are.", 14, COLOR_TEXT, false);
        voiceStatus.setPadding(dp(2), dp(8), dp(2), dp(14));
        content.addView(voiceStatus, new LinearLayout.LayoutParams(-1, -2));
        if (LocalVoiceChat.isOfflineRecognitionAvailable(this)) {
            addPageButton(content, "Listen once", () -> {
                if (localVoiceChat != null) localVoiceChat.listenOnce();
            });
        } else {
            addPageNote(content, "On-device recognition is unavailable on this device. Dcode will not fall back to an online recognizer.");
        }
        addPageButton(content, "End voice chat", () -> {
            finishVoiceConversation();
            renderPage("chat");
        });
        return page;
    }

    private LinearLayout buildSettingsPage() {
        LinearLayout page = createPageShell("Provider settings");
        LinearLayout content = pageContent;
        EditText model = formField("Model", getPreferences(MODE_PRIVATE).getString("model", "gpt-4o-mini"), InputType.TYPE_CLASS_TEXT);
        EditText baseUrl = formField("OpenAI-compatible HTTPS API base URL", getPreferences(MODE_PRIVATE).getString("base_url", "https://api.openai.com/v1"), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        EditText protocol = formField("Protocol: openai, anthropic, or google", getPreferences(MODE_PRIVATE).getString("protocol", "openai"), InputType.TYPE_CLASS_TEXT);
        EditText visionModel = formField("Optional vision adapter model", getPreferences(MODE_PRIVATE).getString("vision_model", ""), InputType.TYPE_CLASS_TEXT);
        EditText apiKey = formField("API key · encrypted on this device", "", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        apiKey.setHint(SecretStore.read(this).isEmpty() ? "Paste API key" : "Saved securely · blank keeps current key");
        CheckBox clearKey = new CheckBox(this);
        clearKey.setText("Remove the saved API key");
        clearKey.setTextColor(COLOR_MUTED);
        clearKey.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        content.addView(model);
        content.addView(baseUrl);
        content.addView(apiKey);
        content.addView(clearKey);
        content.addView(protocol);
        content.addView(visionModel);
        addPageNote(content, "API requests use this endpoint. Selected prompts and project context are sent only when you submit. Accessibility actions require separate approval.");
        addPageButton(content, "Accessibility actions", this::accessibilityMenu);
        addPageButton(content, "Save settings", () -> saveSettings(model, baseUrl, protocol, visionModel, apiKey, clearKey));
        return page;
    }

    private LinearLayout buildSessionsPage() {
        LinearLayout page = createPageShell("Saved sessions");
        LinearLayout content = pageContent;
        addPageButton(content, "Start a new session", () -> {
            createSession();
            resetConversation();
            renderPage("chat");
        });
        addPageNote(content, "Loading saved sessions…");
        return page;
    }

    private LinearLayout buildServerPage() {
        LinearLayout page = createPageShell("Server & tunnel");
        LinearLayout content = pageContent;
        serverPortInput = formField("Port", "4096", InputType.TYPE_CLASS_NUMBER);
        serverPasswordInput = formField("Server password", getPreferences(MODE_PRIVATE).getString("server_password", "DK123"), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        content.addView(serverPortInput);
        content.addView(serverPasswordInput);
        serverResult = text("Server status will appear here.", 13, COLOR_MUTED, false);
        serverResult.setTextIsSelectable(true);
        serverResult.setPadding(dp(14), dp(12), dp(14), dp(12));
        serverResult.setBackground(round(COLOR_SURFACE, 18));
        content.addView(serverResult, new LinearLayout.LayoutParams(-1, -2));
        addPageButton(content, "Start server", () -> runServerActionFromPage(0));
        addPageButton(content, "Stop server", () -> runServerActionFromPage(1));
        addPageButton(content, "Status and port", () -> runServerActionFromPage(2));
        addPageButton(content, "View logs", () -> runServerActionFromPage(3));
        addPageNote(content, "A public Quick Tunnel exposes this authenticated server to the internet until stopped. Use a strong password and keep the tunnel temporary.");
        addPageButton(content, "Start public tunnel", () -> runServerActionFromPage(4));
        addPageButton(content, "Stop tunnel", () -> runServerActionFromPage(5));
        addPageButton(content, "Create one-time pairing code", () -> runServerActionFromPage(6));
        addPageButton(content, "Save server password", () -> runServerActionFromPage(7));
        return page;
    }

    private void runServerActionFromPage(int action) {
        String password = serverPasswordInput == null ? "" : serverPasswordInput.getText().toString();
        int port = 0;
        if (action == 0) {
            try {
                port = Integer.parseInt(serverPortInput.getText().toString());
                if (port < 0 || port > 65535) throw new NumberFormatException();
            } catch (NumberFormatException error) {
                toast("Port must be between 0 and 65535.");
                return;
            }
            if (password.isEmpty()) {
                toast("Server password cannot be empty.");
                return;
            }
            getPreferences(MODE_PRIVATE).edit().putString("server_password", password).apply();
        } else if (action == 4 && ("DK123".equals(password) || password.length() < 12)) {
            toast("Change the default/short password before starting a public tunnel.");
            return;
        }
        if (action == 7) getPreferences(MODE_PRIVATE).edit().putString("server_password", password).apply();
        runServerAction(action, password, port);
    }

    private TextView actionButton(String label, int background, int foreground) {
        TextView view = text(label, 12, foreground, true);
        view.setGravity(Gravity.CENTER);
        view.setMaxLines(2);
        view.setPadding(dp(16), dp(10), dp(16), dp(10));
        view.setMinHeight(dp(48));
        view.setBackground(round(background, 16));
        return view;
    }

    private TextView text(String value, float size, int color, boolean bold) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(TypedValue.COMPLEX_UNIT_SP, size);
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

    private static final class FlowLayout extends ViewGroup {
        private final int columnGap;
        private final int rowGap;

        FlowLayout(Context context, int columnGap, int rowGap) {
            super(context);
            this.columnGap = columnGap;
            this.rowGap = rowGap;
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int widthMode = MeasureSpec.getMode(widthMeasureSpec);
            int availableWidth = widthMode == MeasureSpec.UNSPECIFIED
                    ? Integer.MAX_VALUE
                    : Math.max(0, MeasureSpec.getSize(widthMeasureSpec) - getPaddingLeft() - getPaddingRight());
            int rowWidth = 0;
            int rowHeight = 0;
            int maxRowWidth = 0;
            int totalHeight = getPaddingTop() + getPaddingBottom();
            for (int i = 0; i < getChildCount(); i++) {
                View child = getChildAt(i);
                if (child.getVisibility() == GONE) continue;
                MarginLayoutParams params = (MarginLayoutParams) child.getLayoutParams();
                int childWidthSpec = getChildMeasureSpec(widthMeasureSpec,
                        getPaddingLeft() + getPaddingRight() + params.leftMargin + params.rightMargin,
                        params.width);
                int childHeightSpec = getChildMeasureSpec(heightMeasureSpec,
                        getPaddingTop() + getPaddingBottom() + params.topMargin + params.bottomMargin,
                        params.height);
                child.measure(childWidthSpec, childHeightSpec);
                int childWidth = child.getMeasuredWidth() + params.leftMargin + params.rightMargin;
                int childHeight = child.getMeasuredHeight() + params.topMargin + params.bottomMargin;
                int nextWidth = rowWidth == 0 ? childWidth : rowWidth + columnGap + childWidth;
                if (rowWidth > 0 && nextWidth > availableWidth) {
                    maxRowWidth = Math.max(maxRowWidth, rowWidth);
                    totalHeight += rowHeight + rowGap;
                    rowWidth = childWidth;
                    rowHeight = childHeight;
                } else {
                    rowWidth = nextWidth;
                    rowHeight = Math.max(rowHeight, childHeight);
                }
            }
            maxRowWidth = Math.max(maxRowWidth, rowWidth);
            totalHeight += rowHeight;
            int measuredWidth = resolveSize(maxRowWidth + getPaddingLeft() + getPaddingRight(), widthMeasureSpec);
            int measuredHeight = resolveSize(totalHeight, heightMeasureSpec);
            setMeasuredDimension(measuredWidth, measuredHeight);
        }

        @Override
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            boolean rtl = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            int availableWidth = right - left - getPaddingLeft() - getPaddingRight();
            int rowWidth = 0;
            int rowHeight = 0;
            int y = getPaddingTop();
            int rowStart = rtl ? right - left - getPaddingRight() : getPaddingLeft();
            for (int i = 0; i < getChildCount(); i++) {
                View child = getChildAt(i);
                if (child.getVisibility() == GONE) continue;
                MarginLayoutParams params = (MarginLayoutParams) child.getLayoutParams();
                int childWidth = child.getMeasuredWidth() + params.leftMargin + params.rightMargin;
                int childHeight = child.getMeasuredHeight() + params.topMargin + params.bottomMargin;
                int nextWidth = rowWidth == 0 ? childWidth : rowWidth + columnGap + childWidth;
                if (rowWidth > 0 && nextWidth > availableWidth) {
                    y += rowHeight + rowGap;
                    rowWidth = 0;
                    rowHeight = 0;
                }
                int gap = rowWidth == 0 ? 0 : columnGap;
                if (rtl) {
                    int childRight = rowStart - rowWidth - gap - params.rightMargin;
                    child.layout(childRight - child.getMeasuredWidth(), y + params.topMargin,
                            childRight, y + params.topMargin + child.getMeasuredHeight());
                } else {
                    int childLeft = rowStart + rowWidth + gap + params.leftMargin;
                    child.layout(childLeft, y + params.topMargin,
                            childLeft + child.getMeasuredWidth(), y + params.topMargin + child.getMeasuredHeight());
                }
                rowWidth += gap + childWidth;
                rowHeight = Math.max(rowHeight, childHeight);
            }
        }

        @Override
        protected LayoutParams generateDefaultLayoutParams() {
            return new MarginLayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        }

        @Override
        public LayoutParams generateLayoutParams(AttributeSet attrs) {
            return new MarginLayoutParams(getContext(), attrs);
        }

        @Override
        protected LayoutParams generateLayoutParams(LayoutParams params) {
            return new MarginLayoutParams(params);
        }

        @Override
        protected boolean checkLayoutParams(LayoutParams params) {
            return params instanceof MarginLayoutParams;
        }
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
        sendButton.setText("…");
        sendButton.setContentDescription("Waiting for response");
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
                sendButton.setText("↑");
                sendButton.setContentDescription("Send message");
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
            voiceStatus = text("Offline recognition is unavailable on this device. Dcode will not fall back to an online recognizer; text chat is still available.", 14, COLOR_MUTED, false);
            navigateToPage("voice");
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
        voiceStatus = text("Preparing offline voice…", 13, COLOR_TEXT, false);
        navigateToPage("voice");
        localVoiceChat = new LocalVoiceChat(this, new LocalVoiceChat.Listener() {
            @Override public void onStatus(String message) {
                runOnUiThread(() -> {
                    if (voiceStatus != null && voiceModeActive) voiceStatus.setText(message);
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
        messages.setGravity(Gravity.TOP);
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
        messages.setGravity(Gravity.BOTTOM);
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
    }

    private void showSidebar() {
        navigateToPage("more");
    }

    private void showSessions() {
        navigateToPage("sessions");
        LinearLayout list = pageContent;
        worker.execute(() -> {
            final String json;
            try {
                json = DcodeBridge.nativeListSessions(workspace.getAbsolutePath());
            } catch (Throwable t) {
                runOnUiThread(() -> {
                    if (pageContent == list && "sessions".equals(currentPage)) {
                        list.removeAllViews();
                        addPageNote(list, "Could not load sessions: " + t.getMessage());
                    }
                });
                return;
            }
            runOnUiThread(() -> {
                if (pageContent != list || !"sessions".equals(currentPage)) return;
                list.removeAllViews();
                addPageButton(list, "Start a new session", () -> {
                    createSession();
                    resetConversation();
                    renderPage("chat");
                });
                try {
                    JSONArray rows = new JSONObject(json).optJSONArray("sessions");
                    if (rows == null || rows.length() == 0) {
                        addPageNote(list, "No saved sessions found yet.");
                        return;
                    }
                    for (int i = 0; i < rows.length(); i++) {
                        JSONObject row = rows.getJSONObject(i);
                        String id = row.optString("id");
                        String prompt = row.optString("prompt");
                        if (prompt.length() > 72) prompt = prompt.substring(0, 69) + "…";
                        String label = row.optString("model", "model") + " · "
                                + (prompt.isEmpty() ? "Saved session" : prompt)
                                + " · " + row.optInt("message_count") + " messages";
                        final String savedId = id;
                        addPageButton(list, label, () -> resumeSession(savedId));
                    }
                } catch (Exception e) {
                    addPageNote(list, "Could not parse the saved session list.");
                }
            });
        });
    }

    private void resumeSession(String savedId) {
        if (savedId == null || savedId.isEmpty()) { toast("Session ID is missing."); return; }
        worker.execute(() -> { final String result; try { result=DcodeBridge.nativeResumeSession(sessionId,savedId); } catch(Throwable e) { runOnUiThread(()->toast("Resume failed: "+e.getMessage())); return; }
            runOnUiThread(() -> { status.setText("SESSION RESUMED · CONTINUE BELOW"); renderPage("chat"); appendMessage("DCODE", "Resumed saved session " + savedId + (result==null||result.isEmpty()?"":"\n"+result), false); toast("Session resumed. You can continue in the composer."); });
        });
    }

    private void syncBack() {
        if (projectTree == null) { toast("Choose a project folder first."); return; }
        if (!beginProjectOperation("SYNCING TO SELECTED FOLDER…")) return;
        Uri selectedTree = projectTree;
        worker.execute(() -> {
            ProjectWorkspaceManager.OperationResult result = workspaceManager.syncBack(selectedTree, workspace, null);
            runOnUiThread(() -> {
                finishProjectOperation(result.message);
                if (projectPageStatus != null && "project".equals(currentPage)) {
                    projectPageStatus.setText(result.message + (result.conflicts.isEmpty() ? "" : " Conflicts: " + result.conflicts.size()));
                }
            });
        });
    }

    private void showServer() {
        navigateToPage("server");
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
        if (serverResult != null && "server".equals(currentPage)) {
            serverResult.setText(title + "\n\n" + message);
        } else {
            toast(title + ": " + message);
        }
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
        if (updateOperationActive) return;
        updateOperationActive = true;
        showUpdateProgress("Checking for updates", "Looking for the latest compatible release…", true);
        worker.execute(() -> {
            try {
                PackageInfo info = getPackageManager().getPackageInfo(getPackageName(), 0);
                int installedCode = Build.VERSION.SDK_INT >= 28 ? (int) info.getLongVersionCode() : info.versionCode;
                JSONObject data = new JSONObject(DcodeBridge.nativeCheckUpdate(installedCode, Build.VERSION.SDK_INT));
                if (!data.optBoolean("available")) {
                    runOnUiThread(() -> {
                        dismissUpdateProgress();
                        updateOperationActive = false;
                        toast(data.optString("error", "Dcode is up to date."));
                    });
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
                runOnUiThread(() -> {
                    dismissUpdateProgress();
                    updateOperationActive = false;
                    new AlertDialog.Builder(this).setTitle("Update available").setMessage(detail)
                            .setNegativeButton("Not now", null)
                            .setPositiveButton("Download", (dialog, which) -> downloadUpdate(manifestJson)).show();
                });
            } catch (Throwable error) {
                runOnUiThread(() -> {
                    dismissUpdateProgress();
                    updateOperationActive = false;
                    toast("Update check failed: " + error.getMessage());
                });
            }
        });
    }
    private void downloadUpdate(String manifest) {
        if (updateOperationActive) return;
        updateOperationActive = true;
        final JSONObject update;
        try {
            update = new JSONObject(manifest);
        } catch (Exception error) {
            updateOperationActive = false;
            toast("Could not read the update manifest.");
            return;
        }
        showUpdateProgress("Downloading update", "Connecting to the trusted release host…", false);
        startUpdateProgressPolling(update);
        worker.execute(() -> {
            try {
                JSONObject result = new JSONObject(DcodeBridge.nativeDownloadUpdate(manifest, getCacheDir().getAbsolutePath()));
                if (!result.optBoolean("ok")) throw new Exception(result.optString("error", "download failed"));
                String path = result.optString("path");
                if (path.isEmpty()) throw new Exception("No downloaded APK path was returned.");
                getPreferences(MODE_PRIVATE).edit().putString(UPDATE_MANIFEST, manifest).putString(UPDATE_PATH, path).apply();
                runOnUiThread(() -> {
                    if (updateProgressBar != null) {
                        updateProgressBar.setIndeterminate(false);
                        updateProgressBar.setProgress(updateProgressBar.getMax());
                    }
                    if (updateProgressSubtitle != null) updateProgressSubtitle.setText("Size and SHA-256 verified · opening Android installer…");
                    updateProgressHandler.postDelayed(() -> {
                        dismissUpdateProgress();
                        continueInstallIfAllowed();
                    }, 650);
                });
            } catch (Throwable error) {
                runOnUiThread(() -> {
                    dismissUpdateProgress();
                    updateOperationActive = false;
                    toast("Update download or verification failed: " + error.getMessage());
                });
            }
        });
    }
    private void continueInstallIfAllowed() {
        String path = getPreferences(MODE_PRIVATE).getString(UPDATE_PATH, "");
        if (path.isEmpty()) {
            updateOperationActive = false;
            return;
        }
        if (Build.VERSION.SDK_INT >= 26 && !getPackageManager().canRequestPackageInstalls()) {
            updateOperationActive = false;
            dismissUpdateProgress();
            startActivityForResult(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + getPackageName())), REQUEST_INSTALL_PERMISSION);
            return;
        }
        showUpdateProgress("Preparing installer", "Passing the verified APK to Android…", true);
        worker.execute(() -> installCachedApk(path));
    }

    private void showUpdateProgress(String title, String subtitle, boolean indeterminate) {
        dismissUpdateProgress();
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(22), dp(20), dp(22), dp(18));
        card.setBackground(round(COLOR_SURFACE_2, 24));

        LinearLayout heading = new LinearLayout(this);
        heading.setGravity(Gravity.CENTER_VERTICAL);
        TextView badge = text("D", 20, COLOR_BG, true);
        badge.setGravity(Gravity.CENTER);
        badge.setBackground(round(COLOR_ACCENT, 24));
        heading.addView(badge, new LinearLayout.LayoutParams(dp(44), dp(44)));
        LinearLayout labels = new LinearLayout(this);
        labels.setOrientation(LinearLayout.VERTICAL);
        labels.setPadding(dp(12), 0, 0, 0);
        labels.addView(text("DCODE UPDATE", 10, COLOR_ACCENT, true));
        labels.addView(text("Secure in-app progress", 13, COLOR_MUTED, false));
        heading.addView(labels, new LinearLayout.LayoutParams(0, -2, 1));
        updateProgressDots = text("●  ●  ●", 12, COLOR_ACCENT, true);
        heading.addView(updateProgressDots, new LinearLayout.LayoutParams(-2, -2));
        card.addView(heading, new LinearLayout.LayoutParams(-1, -2));

        TextView titleView = text(title, 19, COLOR_TEXT, true);
        titleView.setPadding(0, dp(18), 0, dp(6));
        card.addView(titleView, new LinearLayout.LayoutParams(-1, -2));
        updateProgressSubtitle = text(subtitle, 13, COLOR_MUTED, false);
        updateProgressSubtitle.setMinHeight(dp(36));
        card.addView(updateProgressSubtitle, new LinearLayout.LayoutParams(-1, -2));

        updateProgressBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        updateProgressBar.setIndeterminate(indeterminate);
        updateProgressBar.setMax(1000);
        if (!indeterminate) updateProgressBar.setProgress(0);
        updateProgressBar.setProgressTintList(android.content.res.ColorStateList.valueOf(COLOR_ACCENT));
        updateProgressBar.setIndeterminateTintList(android.content.res.ColorStateList.valueOf(COLOR_ACCENT));
        LinearLayout.LayoutParams progressParams = new LinearLayout.LayoutParams(-1, dp(6));
        progressParams.topMargin = dp(14);
        card.addView(updateProgressBar, progressParams);

        TextView footer = text("Android will show its own confirmation before installation.", 11, COLOR_MUTED, false);
        footer.setPadding(0, dp(14), 0, 0);
        card.addView(footer, new LinearLayout.LayoutParams(-1, -2));

        updateProgressDialog = new AlertDialog.Builder(this).setView(card).create();
        updateProgressDialog.setCancelable(false);
        updateProgressDialog.setCanceledOnTouchOutside(false);
        updateProgressDialog.setOnDismissListener(dialog -> {
            if (updateDotsAnimator != null) updateDotsAnimator.cancel();
            updateDotsAnimator = null;
            updateProgressDialog = null;
            updateProgressBar = null;
            updateProgressSubtitle = null;
            updateProgressDots = null;
        });
        updateProgressDialog.show();
        if (updateProgressDialog.getWindow() != null) {
            updateProgressDialog.getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
        }
        updateDotsAnimator = ObjectAnimator.ofFloat(updateProgressDots, View.ALPHA, 0.25f, 1f);
        updateDotsAnimator.setDuration(700);
        updateDotsAnimator.setRepeatMode(ObjectAnimator.REVERSE);
        updateDotsAnimator.setRepeatCount(ObjectAnimator.INFINITE);
        updateDotsAnimator.start();
    }

    private void startUpdateProgressPolling(JSONObject manifest) {
        if (updateProgressPoller != null) updateProgressHandler.removeCallbacks(updateProgressPoller);
        final long expectedBytes = manifest.optLong("size_bytes", -1);
        final int versionCode = manifest.optInt("version_code", -1);
        final File partial = new File(getCacheDir(), "dcode-beta-" + versionCode + ".apk.part");
        updateProgressPoller = new Runnable() {
            @Override public void run() {
                if (updateProgressDialog == null || updateProgressBar == null || updateProgressSubtitle == null) return;
                long downloaded = partial.isFile() ? partial.length() : 0;
                if (expectedBytes > 0 && downloaded >= expectedBytes) {
                    updateProgressBar.setIndeterminate(true);
                    updateProgressSubtitle.setText("Download complete · checking exact size and SHA-256…");
                } else if (expectedBytes > 0 && downloaded > 0) {
                    updateProgressBar.setIndeterminate(false);
                    int progress = (int) Math.min(990L, downloaded * 1000L / expectedBytes);
                    updateProgressBar.setProgress(progress);
                    int percent = (int) Math.min(99L, downloaded * 100L / expectedBytes);
                    updateProgressSubtitle.setText("Downloading APK · " + percent + "%");
                } else {
                    updateProgressBar.setIndeterminate(true);
                    updateProgressSubtitle.setText("Connecting to the trusted release host…");
                }
                updateProgressHandler.postDelayed(this, 180);
            }
        };
        updateProgressHandler.post(updateProgressPoller);
    }

    private void dismissUpdateProgress() {
        if (updateProgressPoller != null) updateProgressHandler.removeCallbacks(updateProgressPoller);
        updateProgressPoller = null;
        if (updateProgressDialog != null && updateProgressDialog.isShowing()) updateProgressDialog.dismiss();
    }
    private void installCachedApk(String path) {
        PackageInstaller installer=getPackageManager().getPackageInstaller(); int id=-1;
        try { File apk=new File(path); if(!apk.isFile())throw new Exception("Downloaded APK is missing."); PackageInstaller.SessionParams params=new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL); params.setAppPackageName("com.dikaofcx.dcode"); id=installer.createSession(params); try(PackageInstaller.Session session=installer.openSession(id); InputStream in=new FileInputStream(apk); OutputStream out=session.openWrite("base.apk",0,apk.length())){byte[] b=new byte[65536];int n;while((n=in.read(b))!=-1)out.write(b,0,n);session.fsync(out); Intent callback=new Intent(this,UpdateInstallReceiver.class).setAction(UpdateInstallReceiver.ACTION_INSTALL_STATUS); PendingIntent pi=PendingIntent.getBroadcast(this,0,callback,PendingIntent.FLAG_UPDATE_CURRENT|PendingIntent.FLAG_MUTABLE); session.commit(pi.getIntentSender());} runOnUiThread(()->{dismissUpdateProgress();updateOperationActive=false;}); } catch(Throwable e){if(id>=0)try{installer.abandonSession(id);}catch(Throwable ignored){} runOnUiThread(()->{dismissUpdateProgress();updateOperationActive=false;toast("Install preparation failed: "+e.getMessage());});}
    }

    private void showSettings() {
        navigateToPage("settings");
    }

    private void saveSettings(EditText model, EditText baseUrl, EditText protocol, EditText visionModel,
                              EditText apiKey, CheckBox clearKey) {
        String nextModel = model.getText().toString().trim();
        String nextBase = baseUrl.getText().toString().trim();
        String nextProtocol = protocol.getText().toString().trim().toLowerCase(java.util.Locale.ROOT);
        String nextVisionModel = visionModel.getText().toString().trim();
        if (nextModel.isEmpty() || nextBase.isEmpty()) {
            toast("Model and endpoint are required.");
            return;
        }
        if (!nextProtocol.equals("openai") && !nextProtocol.equals("anthropic") && !nextProtocol.equals("google")) {
            toast("Protocol must be openai, anthropic, or google.");
            return;
        }
        Uri endpoint = Uri.parse(nextBase);
        if (!"https".equalsIgnoreCase(endpoint.getScheme()) || endpoint.getHost() == null) {
            toast("Endpoint must be a valid HTTPS URL.");
            return;
        }
        try {
            if (clearKey.isChecked()) {
                SecretStore.clear(this);
            } else if (!apiKey.getText().toString().isEmpty()) {
                SecretStore.save(this, apiKey.getText().toString());
            }
        } catch (Exception error) {
            toast("Could not save the API key: " + error.getMessage());
            return;
        }
        getPreferences(MODE_PRIVATE).edit()
                .putString("model", nextModel)
                .putString("base_url", nextBase)
                .putString("protocol", nextProtocol)
                .putString("vision_model", nextVisionModel)
                .apply();
        createSession();
        toast("Provider settings saved.");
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
        field.setMinHeight(dp(52));
        field.setBackground(round(COLOR_SURFACE, 14));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(5);
        params.bottomMargin = dp(5);
        field.setLayoutParams(params);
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

    private void activatePendingProjectTree() {
        if (pendingProjectTree == null) return;
        if (!beginProjectOperation("IMPORTING FOLDER INTO WORKING COPY…")) return;
        final Uri selected = pendingProjectTree;
        final int selectedFlags = pendingProjectTreeFlags;
        final Uri previousTree = projectTree;
        worker.execute(() -> {
            boolean hadPermission = workspaceManager.hasReadWriteTreePermission(selected);
            ProjectWorkspaceManager.OperationResult result;
            try {
                workspaceManager.persistTreePermission(selected, selectedFlags);
                result = workspaceManager.importTree(selected, workspace, null);
            } catch (Exception error) {
                result = ProjectWorkspaceManager.OperationResult.fail("Folder access failed: " + error.getMessage());
            }
            if (!result.success && !hadPermission) workspaceManager.releaseTreePermission(selected);
            if (result.success) {
                String nextName = "Folder · " + folderDisplayName(selected);
                getPreferences(MODE_PRIVATE).edit()
                        .putString(PREF_PROJECT_TREE_URI, selected.toString())
                        .putString(PREF_PROJECT_TREE_NAME, nextName)
                        .apply();
                if (previousTree != null && !previousTree.equals(selected)) workspaceManager.releaseTreePermission(previousTree);
                runOnUiThread(() -> {
                    if (isFinishing()) return;
                    projectTree = selected;
                    pendingProjectTree = null;
                    pendingProjectTreeFlags = 0;
                    pendingProjectZip = null;
                    projectRestoreMessage = "";
                    projectName = nextName;
                    projectLabel.setText(projectName);
                    projectLabel.setContentDescription("Open project page. " + projectName);
                    resetConversation();
                    renderPage("project");
                    createSession();
                    finishProjectOperation("Folder imported to the active Rust working copy. Changes return to the selected folder only when you choose Sync.");
                });
            } else {
                final String message = result.message;
                runOnUiThread(() -> {
                    finishProjectOperation("Folder import failed: " + message + " The previous project remains active.");
                    if (projectPageStatus != null && "project".equals(currentPage)) {
                        projectPageStatus.setText("Import failed; previous project remains active. You can retry or cancel.");
                    }
                });
            }
        });
    }

    private void showAttachmentOptions() {
        if (busy || projectOperation) {
            toast("Wait for the current task to finish first.");
            return;
        }
        navigateToPage("attachments");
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
        if (requestCode == REQUEST_INSTALL_PERMISSION) {
            if (Build.VERSION.SDK_INT >= 26 && getPackageManager().canRequestPackageInstalls()) {
                continueInstallIfAllowed();
            } else {
                updateOperationActive = false;
                dismissUpdateProgress();
                toast("Allow installs from this source to continue; the verified APK is retained.");
            }
            return;
        }
        if (resultCode != RESULT_OK || data == null || data.getData() == null) { return; }
        Uri uri = data.getData();
        if (requestCode == REQUEST_ATTACHMENT_IMAGE) {
            attachImage(uri);
        } else if (requestCode == REQUEST_ATTACHMENT_TEXT) {
            attachTextDocument(uri);
        } else if (requestCode == REQUEST_TREE) {
            pendingProjectTree = uri;
            pendingProjectTreeFlags = data.getFlags();
            pendingProjectZip = null;
            renderPage("project");
        } else if (requestCode == REQUEST_IMPORT) {
            pendingProjectZip = uri;
            pendingProjectTree = null;
            pendingProjectTreeFlags = 0;
            renderPage("project");
        } else if (requestCode == REQUEST_EXPORT) {
            exportProject(uri);
        }
    }

    private void importProject(Uri uri) {
        if (!beginProjectOperation("IMPORTING ZIP…")) return;
        Uri previousTree = projectTree;
        worker.execute(() -> importProjectWorker(uri, previousTree));
    }

    private void importProjectWorker(Uri uri, Uri previousTree) {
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
            if (previousTree != null) {
                getPreferences(MODE_PRIVATE).edit().remove(PREF_PROJECT_TREE_URI).remove(PREF_PROJECT_TREE_NAME).apply();
                workspaceManager.releaseTreePermission(previousTree);
            }
            final String importedName = "Imported project · " + Math.max(1, entries - 1) + " entries";
            runOnUiThread(() -> {
                if (isFinishing()) return;
                projectName = importedName;
                projectTree = null;
                pendingProjectZip = null;
                projectLabel.setText(projectName);
                projectLabel.setContentDescription("Open project page. " + projectName);
                resetConversation();
                renderPage("project");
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
