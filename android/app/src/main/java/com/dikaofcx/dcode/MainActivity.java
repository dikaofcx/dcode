package com.dikaofcx.dcode;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.Manifest;
import android.app.PendingIntent;
import android.content.pm.PackageManager;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageInfo;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.res.Configuration;
import android.provider.Settings;
import org.json.JSONArray;
import org.json.JSONObject;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RadialGradient;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.content.res.ColorStateList;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.provider.OpenableColumns;
import android.speech.SpeechRecognizer;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.text.Spannable;
import android.text.SpannableStringBuilder;
import android.text.TextPaint;
import android.text.method.LinkMovementMethod;
import android.text.style.BackgroundColorSpan;
import android.text.style.ClickableSpan;
import android.text.style.ForegroundColorSpan;
import android.text.style.StyleSpan;
import android.text.style.TypefaceSpan;
import android.util.AttributeSet;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewParent;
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
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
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
import java.io.IOException;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.Proxy;
import java.net.URL;
import java.util.ArrayList;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;
import java.util.zip.ZipOutputStream;
import javax.net.ssl.HttpsURLConnection;

public final class MainActivity extends Activity {
    private static final int REQUEST_IMPORT = 101;
    private static final int REQUEST_EXPORT = 102;
    private static final int REQUEST_TREE = 103;
    private static final int REQUEST_INSTALL_PERMISSION = 104;
    private static final int REQUEST_RECORD_AUDIO = 105;
    private static final int REQUEST_ATTACHMENT_IMAGE = 106;
    private static final int REQUEST_ATTACHMENT_TEXT = 107;
    private static final int REQUEST_SESSION_EXPORT = 108;
    private static final int REQUEST_STORAGE_ACCESS = 109;
    private static final int REQUEST_LEGACY_STORAGE = 110;
    private static final String UPDATE_MANIFEST = "pending_update_manifest";
    private static final String UPDATE_PATH = "pending_update_path";
    private static final String PREF_PROJECT_TREE_URI = "project_tree_uri";
    private static final String PREF_PROJECT_TREE_NAME = "project_tree_name";
    private static final String PREF_PROJECT_LOCAL_REQUIRED = "project_local_required";
    private int COLOR_BG = Color.rgb(11, 14, 18);
    private int COLOR_SURFACE = Color.rgb(20, 25, 31);
    private int COLOR_SURFACE_2 = Color.rgb(29, 35, 43);
    private int COLOR_TEXT = Color.rgb(236, 239, 232);
    private int COLOR_MUTED = Color.rgb(149, 160, 169);
    private int COLOR_ACCENT = Color.rgb(182, 243, 106);
    private int COLOR_ACCENT_ON = Color.rgb(11, 14, 18);
    private int COLOR_ACCENT_CONTAINER = Color.rgb(37, 53, 27);
    private boolean darkPalette = true;

    private boolean keyboardVisible;
    private static final class UiTokens {
        static final int SCREEN_MARGIN = 16;
        static final int SCREEN_MARGIN_LARGE = 20;
        static final int LARGE_WIDTH_DP = 400;
        static final int SPACE_4 = 4;
        static final int SPACE_8 = 8;
        static final int SPACE_12 = 12;
        static final int SPACE_16 = 16;
        static final int SPACE_20 = 20;
        static final int RADIUS_SM = 14;
        static final int RADIUS_MD = 20;
        static final int RADIUS_LG = 28;
        static final int RADIUS_XL = 36;
        static final int RADIUS_CAPSULE = 999;
        static final int TOUCH_TARGET = 48;
        static final int DOCK_CLEARANCE = 88;
    }
    private static final int MAX_IMAGE_ATTACHMENT_BYTES = 4_000_000;
    private static final int MAX_TEXT_ATTACHMENT_BYTES = 48 * 1024;
    private static final int MAX_IMPORT_ENTRIES = 10000;
    private static final long MAX_IMPORT_BYTES = 256L * 1024L * 1024L;
    private static final String PREFS = "dcode-settings";

    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final ExecutorService updaterWorker = Executors.newSingleThreadExecutor();
    private final ExecutorService projectSearchWorker = Executors.newSingleThreadExecutor();
    private final ExecutorService markdownImageWorker = Executors.newFixedThreadPool(2);
    private LinearLayout appShell;
    private LinearLayout root;
    private FrameLayout pageHost;
    private LinearLayout bottomNavigation;
    private Object backCallback;
    private LinearLayout pageContent;
    private TextView[] navigationItems;
    private LinearLayout[] navigationContainers;
    private LineIconView[] navigationIcons;
    private int selectedDockIndex = -1;
    private LinearLayout messages;
    private LinearLayout emptyState;
    private TextView status;
    private TextView projectLabel;
    private View projectHeaderAction;
    private TextView privacyNote;
    private EditText promptInput;
    private TextView sendButton;
    private AnimatedDotsView sendProgressDots;
    private LinearLayout attachmentPreviewTray;
    private final ArrayList<File> pendingImageAttachments = new ArrayList<>();
    private TextView voiceStateLabel;
    private View voiceStateIndicator;
    private TextView voiceCallTimer;
    private TextView voiceMuteButton;
    private TextView voiceRetryButton;
    private VoiceWaveformView voiceWaveform;
    private AnimatedOrbView voiceOrb;
    private View thinkingIndicator;
    private TextView thinkingStatusLabel;
    private File workspace;
    private ProjectFileBrowserView projectBrowserView;
    private long sessionId;
    private long sessionGeneration;
    private final ConversationGeneration conversationGeneration = new ConversationGeneration();
    private boolean selectingSavedSessions;
    private final java.util.LinkedHashSet<String> selectedSavedSessions = new java.util.LinkedHashSet<>();
    private ArrayList<String> pendingSessionExportIds = new ArrayList<>();
    private String projectName = "On-device project";
    private boolean busy;
    private boolean projectOperation;
    private AlertDialog folderImportProgressDialog;
    private TextView folderImportProgressText;
    private TextView folderImportCancelButton;
    private ProgressBar folderImportProgressBar;
    private Uri projectTree;
    private Uri pendingProjectTree;
    private int pendingProjectTreeFlags;
    private Uri pendingProjectZip;
    private String projectRestoreMessage = "";
    private boolean projectWorkspaceBlocked;
    private TextView projectPageStatus;
    private TextView serverResult;
    private EditText serverPasswordInput;
    private EditText serverPortInput;
    private AlertDialog updateProgressDialog;
    private TextView updateProgressSubtitle;
    private AnimatedDotsView updateProgressDots;
    private ProgressBar updateProgressBar;
    private final Handler updateProgressHandler = new Handler(Looper.getMainLooper());
    private final Handler voiceRetryHandler = new Handler(Looper.getMainLooper());
    private final Handler voiceTimerHandler = new Handler(Looper.getMainLooper());
    private final Handler projectSearchHandler = new Handler(Looper.getMainLooper());
    private Runnable updateProgressPoller;
    private Runnable updateCheckTimeout;
    private long updateCheckGeneration;
    private Runnable projectSearchDebouncer;
    private volatile long projectSearchGeneration;
    private Runnable voiceRetryRunnable;
    private Runnable voiceTimerRunnable;
    private Dialog attachmentSheet;
    private long voiceCallStartedAtElapsedMs;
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
    private boolean voiceMuted;
    private boolean voiceOfflineUnavailable;
    private boolean voiceStartPending;
    private int voiceCurrentEvent = DcodeBridge.VOICE_EVENT_START;
    private long voiceCallGeneration;

    private void applyPalette() {
        int nightMode = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        darkPalette = nightMode != Configuration.UI_MODE_NIGHT_NO;
        if (darkPalette) {
            COLOR_BG = Color.rgb(11, 14, 18);
            COLOR_SURFACE = Color.rgb(20, 25, 31);
            COLOR_SURFACE_2 = Color.rgb(29, 35, 43);
            COLOR_TEXT = Color.rgb(236, 239, 232);
            COLOR_MUTED = Color.rgb(160, 169, 177);
            COLOR_ACCENT = Color.rgb(182, 243, 106);
            COLOR_ACCENT_ON = COLOR_BG;
            COLOR_ACCENT_CONTAINER = Color.rgb(37, 53, 27);
        } else {
            COLOR_BG = Color.rgb(245, 246, 242);
            COLOR_SURFACE = Color.rgb(255, 255, 255);
            COLOR_SURFACE_2 = Color.rgb(233, 237, 230);
            COLOR_TEXT = Color.rgb(24, 31, 25);
            COLOR_MUTED = Color.rgb(83, 94, 84);
            COLOR_ACCENT = Color.rgb(78, 112, 37);
            COLOR_ACCENT_ON = Color.WHITE;
            COLOR_ACCENT_CONTAINER = Color.rgb(221, 234, 207);
        }
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        applyPalette();
        workspaceManager = new ProjectWorkspaceManager(this);
        Window window = getWindow();
        window.setStatusBarColor(Color.TRANSPARENT);
        window.setNavigationBarColor(Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 29) {
            window.setNavigationBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
        }
        int systemBarFlags = darkPalette ? 0
                : View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
        window.getDecorView().setSystemUiVisibility(systemBarFlags);
        workspace = new File(getFilesDir(), "workspace");
        File rollback = new File(getFilesDir(), "workspace-import-rollback");
        if (!workspace.exists() && rollback.isDirectory()) rollback.renameTo(workspace);
        else if (workspace.exists() && rollback.exists()) deleteRecursively(rollback);
        if (!workspace.exists()) workspace.mkdirs();
        restoreProjectTree();
        buildUi();
        createSession();
        if (Build.VERSION.SDK_INT >= 33) {
            android.window.OnBackInvokedCallback callback = this::handleSystemBack;
            backCallback = callback;
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback);
        }
    }

    @SuppressLint("GestureBackNavigation")
    @Override
    public void onBackPressed() {
        if (Build.VERSION.SDK_INT >= 33) {
            handleSystemBack();
            return;
        }
        if (handlePageBack()) return;
        super.onBackPressed();
    }

    private void handleSystemBack() {
        if (handlePageBack()) return;
        finish();
    }

    private boolean handlePageBack() {
        if (!"chat".equals(currentPage)) {
            if ("voice".equals(currentPage)) finishVoiceConversation();
            navigateBack();
            return true;
        }
        return false;
    }

    private void restoreProjectTree() {
        android.content.SharedPreferences preferences = getPreferences(MODE_PRIVATE);
        String saved = preferences.getString(PREF_PROJECT_TREE_URI, "");
        if (saved == null || saved.isEmpty()) {
            if (preferences.getBoolean(PREF_PROJECT_LOCAL_REQUIRED, false)) {
                blockUnavailableProject(preferences,
                        "A local Project folder still needs to be connected. Grant any required storage access, then choose a supported local folder; Dcode will not use its app-private workspace as a substitute.");
            }
            return;
        }
        Uri restored = Uri.parse(saved);
        if (workspaceManager.hasReadWriteTreePermission(restored)) {
            try {
                File selectedRoot = LocalProjectPathResolver.resolveWithAccessCheck(this, restored);
                if (selectedRoot == null || !selectedRoot.isDirectory())
                    throw new java.io.IOException("The saved folder is not available as a local directory.");
                workspace = selectedRoot;
                projectTree = restored;
                projectName = preferences.getString(PREF_PROJECT_TREE_NAME, "");
                if (projectName == null || projectName.isEmpty()) {
                    projectName = "Folder · " + folderDisplayName(restored);
                }
                projectWorkspaceBlocked = false;
                preferences.edit().putBoolean(PREF_PROJECT_LOCAL_REQUIRED, false).apply();
            } catch (Exception error) {
                blockUnavailableProject(preferences, "Direct access to the saved Project folder is unavailable: "
                        + error.getMessage() + " Reconnect it before using the agent; Dcode will not switch to a different workspace.");
            }
        } else {
            projectTree = null;
            blockUnavailableProject(preferences, "Android no longer grants access to the previously connected Project folder. Choose it again to reconnect; agent work is paused so it cannot continue in a different workspace.");
        }
    }

    private void blockUnavailableProject(android.content.SharedPreferences preferences, String message) {
        projectWorkspaceBlocked = true;
        preferences.edit().putBoolean(PREF_PROJECT_LOCAL_REQUIRED, true).apply();
        String savedName = preferences.getString(PREF_PROJECT_TREE_NAME, "");
        projectName = savedName == null || savedName.isEmpty()
                ? "Project folder needs access" : savedName + " · reconnect required";
        projectRestoreMessage = message;
        closeSession();
        updateProjectHeaderLabel();
    }

    private void updateProjectHeaderLabel() {
        if (projectLabel != null) {
            projectLabel.setText(projectName);
            projectLabel.setContentDescription(projectName);
        }
        if (projectHeaderAction != null) {
            projectHeaderAction.setContentDescription("Open project page. " + projectName);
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
        root.setPadding(dp(screenMargin()), dp(UiTokens.SPACE_8),
                dp(screenMargin()), dp(UiTokens.DOCK_CLEARANCE));

        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        FrameLayout menu = new FrameLayout(this);
        menu.setBackground(rippleRound(COLOR_SURFACE_2, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_MD));
        menu.setContentDescription("Open Dcode menu");
        menu.setFocusable(true);
        LineIconView menuIcon = new LineIconView(this, "menu");
        menuIcon.setTint(COLOR_TEXT);
        menu.addView(menuIcon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        menu.setOnClickListener(v -> showSidebar());
        header.addView(menu, new LinearLayout.LayoutParams(dp(UiTokens.TOUCH_TARGET), dp(UiTokens.TOUCH_TARGET)));
        LinearLayout identity = new LinearLayout(this);
        identity.setOrientation(LinearLayout.VERTICAL);
        identity.setGravity(Gravity.CENTER_VERTICAL);
        identity.setPadding(dp(UiTokens.SPACE_12), 0, dp(UiTokens.SPACE_8), 0);
        identity.setMinimumHeight(dp(UiTokens.TOUCH_TARGET));
        identity.setFocusable(true);
        identity.setContentDescription("Open project page. " + projectName);
        identity.setBackground(rippleRound(Color.TRANSPARENT, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_MD));
        identity.setOnClickListener(v -> navigateToPage("project"));
        projectHeaderAction = identity;
        TextView title = text("Dcode", 20, COLOR_TEXT, true);
        identity.addView(title);
        projectLabel = text(projectName, 11, COLOR_MUTED, false);
        projectLabel.setSingleLine(true);
        projectLabel.setEllipsize(android.text.TextUtils.TruncateAt.END);
        projectLabel.setContentDescription(projectName);
        identity.addView(projectLabel);
        header.addView(identity, new LinearLayout.LayoutParams(0, -2, 1));
        FrameLayout newChat = new FrameLayout(this);
        newChat.setBackground(rippleRound(COLOR_SURFACE_2, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_MD));
        newChat.setContentDescription("Start a new chat");
        newChat.setFocusable(true);
        LineIconView composeIcon = new LineIconView(this, "compose");
        composeIcon.setTint(COLOR_TEXT);
        newChat.addView(composeIcon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        newChat.setOnClickListener(v -> {
            createSession();
            resetConversation();
            renderPage("chat");
        });
        header.addView(newChat, new LinearLayout.LayoutParams(dp(UiTokens.TOUCH_TARGET), dp(UiTokens.TOUCH_TARGET)));
        FrameLayout voiceCallButton = new FrameLayout(this);
        voiceCallButton.setBackground(rippleRound(COLOR_SURFACE_2, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_MD));
        voiceCallButton.setContentDescription("Start a separate voice call with Dcode using on-device speech when available");
        voiceCallButton.setFocusable(true);
        LineIconView callIcon = new LineIconView(this, "call");
        callIcon.setTint(COLOR_TEXT);
        voiceCallButton.addView(callIcon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        voiceCallButton.setOnClickListener(v -> startVoiceConversation());
        LinearLayout.LayoutParams callActionParams = new LinearLayout.LayoutParams(
                dp(UiTokens.TOUCH_TARGET), dp(UiTokens.TOUCH_TARGET));
        callActionParams.setMarginStart(dp(UiTokens.SPACE_4));
        header.addView(voiceCallButton, callActionParams);
        root.addView(header, new LinearLayout.LayoutParams(-1, -2));

        status = text("", 12, COLOR_ACCENT, true);
        status.setMaxLines(1);
        status.setEllipsize(android.text.TextUtils.TruncateAt.END);
        status.setPadding(dp(4), dp(6), dp(4), dp(4));
        status.setVisibility(View.GONE);
        root.addView(status, new LinearLayout.LayoutParams(-1, -2));

        FrameLayout chatArea = new FrameLayout(this);
        chatArea.setClipChildren(false);
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setClipToPadding(false);
        scroll.setPadding(0, dp(UiTokens.TOUCH_TARGET + UiTokens.SPACE_8), 0, 0);
        messages = new LinearLayout(this);
        messages.setOrientation(LinearLayout.VERTICAL);
        messages.setGravity(Gravity.BOTTOM);
        messages.setPadding(0, dp(UiTokens.SPACE_8), 0, dp(UiTokens.SPACE_12));
        emptyState = buildEmptyState();
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
        scroll.addView(messages, new ScrollView.LayoutParams(-1, -2));
        chatArea.addView(scroll, new FrameLayout.LayoutParams(-1, -1));
        root.addView(chatArea, new LinearLayout.LayoutParams(-1, 0, 1));

        HorizontalScrollView attachmentScroll = new HorizontalScrollView(this);
        attachmentScroll.setHorizontalScrollBarEnabled(false);
        attachmentPreviewTray = new LinearLayout(this);
        attachmentPreviewTray.setOrientation(LinearLayout.HORIZONTAL);
        attachmentPreviewTray.setPadding(0, dp(4), 0, dp(4));
        attachmentScroll.addView(attachmentPreviewTray,
                new HorizontalScrollView.LayoutParams(-2, -2));
        attachmentScroll.setVisibility(View.GONE);
        root.addView(attachmentScroll, new LinearLayout.LayoutParams(-1, -2));

        LinearLayout composer = new LinearLayout(this);
        composer.setOrientation(LinearLayout.HORIZONTAL);
        composer.setGravity(Gravity.CENTER_VERTICAL);
        composer.setPadding(dp(6), dp(4), dp(6), dp(4));
        composer.setBackground(rippleRound(COLOR_SURFACE_2, withAlpha(COLOR_TEXT, 20), UiTokens.RADIUS_LG));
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
        FrameLayout attachButton = new FrameLayout(this);
        attachButton.setBackground(rippleRound(Color.TRANSPARENT, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_CAPSULE));
        attachButton.setContentDescription("Attach an image or text document");
        attachButton.setFocusable(true);
        LineIconView attachIcon = new LineIconView(this, "attach");
        attachIcon.setTint(COLOR_TEXT);
        attachButton.addView(attachIcon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        attachButton.setOnClickListener(v -> showAttachmentOptions());
        composer.addView(attachButton, new LinearLayout.LayoutParams(dp(UiTokens.TOUCH_TARGET), dp(UiTokens.TOUCH_TARGET)));
        composer.addView(promptInput, new LinearLayout.LayoutParams(0, -2, 1));

        sendButton = text("↑", 18, COLOR_ACCENT_ON, true);
        sendButton.setGravity(Gravity.CENTER);
        sendButton.setBackground(rippleRound(COLOR_ACCENT, withAlpha(COLOR_ACCENT_ON, 28), UiTokens.RADIUS_CAPSULE));
        sendButton.setMinWidth(dp(UiTokens.TOUCH_TARGET));
        sendButton.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        sendButton.setContentDescription("Send message");
        sendButton.setOnClickListener(v -> sendPrompt());
        FrameLayout sendButtonFrame = new FrameLayout(this);
        sendButtonFrame.addView(sendButton, new FrameLayout.LayoutParams(-1, -1));
        sendProgressDots = new AnimatedDotsView(this);
        sendProgressDots.setDotColor(COLOR_ACCENT_ON);
        sendProgressDots.setVisibility(View.GONE);
        sendButtonFrame.addView(sendProgressDots,
                new FrameLayout.LayoutParams(dp(42), dp(22), Gravity.CENTER));
        composer.addView(sendButtonFrame, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout.LayoutParams composerParams = new LinearLayout.LayoutParams(-1, -2);
        composerParams.topMargin = dp(8);
        root.addView(composer, composerParams);
        renderAttachmentTray();

        appShell = new LinearLayout(this);
        appShell.setOrientation(LinearLayout.VERTICAL);
        appShell.setBackgroundColor(COLOR_BG);
        appShell.setClipToPadding(false);
        pageHost = new FrameLayout(this);
        pageHost.addView(root, new FrameLayout.LayoutParams(-1, -1));
        appShell.addView(pageHost, new LinearLayout.LayoutParams(-1, 0, 1));
        bottomNavigation = createBottomNavigation();
        bottomNavigation.addOnLayoutChangeListener((view, left, top, right, bottom,
                oldLeft, oldTop, oldRight, oldBottom) -> updateDockClearance());
        FrameLayout.LayoutParams dockParams = new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM);
        pageHost.addView(bottomNavigation, dockParams);
        appShell.setOnApplyWindowInsetsListener((view, insets) -> {
            int left = 0;
            int top = 0;
            int right = 0;
            int bottom = 0;
            boolean imeVisible = false;
            if (Build.VERSION.SDK_INT >= 30) {
                int safeTypes = WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout();
                android.graphics.Insets safe = insets.getInsets(safeTypes);
                android.graphics.Insets ime = insets.getInsets(WindowInsets.Type.ime());
                left = safe.left;
                top = safe.top;
                right = safe.right;
                bottom = Math.max(safe.bottom, ime.bottom);
                imeVisible = insets.isVisible(WindowInsets.Type.ime());
            } else {
                left = insets.getSystemWindowInsetLeft();
                top = insets.getSystemWindowInsetTop();
                right = insets.getSystemWindowInsetRight();
                bottom = insets.getSystemWindowInsetBottom();
            }
            appShell.setPadding(left, top, right, bottom);
            keyboardVisible = imeVisible;
            if (bottomNavigation != null && Build.VERSION.SDK_INT >= 30) {
                bottomNavigation.setVisibility(imeVisible ? View.GONE : View.VISIBLE);
            }
            updateDockClearance();
            if (privacyNote != null && Build.VERSION.SDK_INT >= 30) {
                privacyNote.setVisibility(imeVisible ? View.GONE : View.VISIBLE);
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
        AnimatedOrbView orb = new AnimatedOrbView(this);
        orb.setState(DcodeBridge.VOICE_EVENT_READY, 0f);
        LinearLayout.LayoutParams orbParams = new LinearLayout.LayoutParams(dp(104), dp(104));
        orbParams.gravity = Gravity.CENTER_HORIZONTAL;
        orbParams.topMargin = dp(26);
        orbParams.bottomMargin = dp(10);
        suggestions.addView(orb, orbParams);
        TextView greeting = text("Hey! What can I help you with today?", 21, COLOR_TEXT, true);
        greeting.setGravity(Gravity.CENTER);
        greeting.setPadding(dp(8), 0, dp(8), dp(14));
        suggestions.addView(greeting, new LinearLayout.LayoutParams(-1, -2));
        TextView heading = text("Start with", 13, COLOR_MUTED, true);
        heading.setPadding(dp(4), 0, 0, dp(8));
        suggestions.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        addStarterAction(suggestions, "folder", "Explore this project", "Explain this project and its main files.");
        addStarterAction(suggestions, "idea", "Plan a feature", "Help me plan a useful feature for this project.");
        addStarterAction(suggestions, "bug", "Fix a bug", "Help me investigate and fix a bug in this project.");
        return suggestions;
    }

    private void addStarterAction(LinearLayout parent, String symbol, String title, String prompt) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(UiTokens.SPACE_8), dp(UiTokens.SPACE_4),
                dp(UiTokens.SPACE_8), dp(UiTokens.SPACE_4));
        row.setBackground(rippleRound(COLOR_SURFACE, withAlpha(COLOR_TEXT, 20), UiTokens.RADIUS_MD));
        row.setContentDescription(title + ". Fill the composer with a suggested prompt.");
        row.setFocusable(true);
        LineIconView icon = new LineIconView(this, symbol);
        icon.setTint(COLOR_MUTED);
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
        bar.setGravity(Gravity.CENTER_HORIZONTAL | Gravity.BOTTOM);
        bar.setPadding(dp(screenMargin()), 0, dp(screenMargin()), dp(UiTokens.SPACE_12));
        bar.setBackgroundColor(Color.TRANSPARENT);
        LinearLayout dock = new LinearLayout(this);
        dock.setGravity(Gravity.CENTER_VERTICAL);
        dock.setPadding(dp(UiTokens.SPACE_4), dp(UiTokens.SPACE_4),
                dp(UiTokens.SPACE_4), dp(UiTokens.SPACE_4));
        dock.setBackground(glassSurface(UiTokens.RADIUS_CAPSULE));
        dock.setElevation(dp(UiTokens.SPACE_8));
        bar.addView(dock, new LinearLayout.LayoutParams(-1, -2));
        String[] labels = {"Chat", "Project", "More"};
        String[] routes = {"chat", "project", "more"};
        String[] icons = {"chat", "folder", "more"};
        navigationItems = new TextView[labels.length];
        navigationContainers = new LinearLayout[labels.length];
        navigationIcons = new LineIconView[labels.length];
        for (int i = 0; i < labels.length; i++) {
            final String route = routes[i];
            LinearLayout item = new LinearLayout(this);
            item.setOrientation(LinearLayout.VERTICAL);
            item.setGravity(Gravity.CENTER);
            item.setMinimumHeight(dp(UiTokens.TOUCH_TARGET));
            item.setPadding(dp(UiTokens.SPACE_4), dp(UiTokens.SPACE_4),
                    dp(UiTokens.SPACE_4), dp(UiTokens.SPACE_4));
            item.setBackground(rippleRound(Color.TRANSPARENT, withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_CAPSULE));
            item.setFocusable(true);
            LineIconView icon = new LineIconView(this, icons[i]);
            icon.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            TextView label = text(labels[i], 12, COLOR_MUTED, false);
            label.setGravity(Gravity.CENTER);
            label.setIncludeFontPadding(true);
            item.addView(icon, new LinearLayout.LayoutParams(dp(22), dp(22)));
            LinearLayout.LayoutParams labelParams = new LinearLayout.LayoutParams(-1, -2);
            labelParams.topMargin = dp(UiTokens.SPACE_4);
            item.addView(label, labelParams);
            item.setOnClickListener(v -> {
                v.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK);
                navigateToPage(route);
            });
            navigationContainers[i] = item;
            navigationIcons[i] = icon;
            navigationItems[i] = label;
            dock.addView(item, new LinearLayout.LayoutParams(0, -2, 1));
        }
        return bar;
    }

    private void updateNavigationSelection() {
        if (navigationItems == null || navigationContainers == null || navigationIcons == null) return;
        int selected = ("chat".equals(currentPage) || "attachments".equals(currentPage) || "voice".equals(currentPage))
                ? 0 : "project".equals(currentPage) ? 1 : 2;
        int previousSelected = selectedDockIndex;
        boolean switchingTabs = previousSelected >= 0 && previousSelected != selected;
        for (int i = 0; i < navigationItems.length; i++) {
            boolean active = i == selected;
            navigationItems[i].setTextColor(active ? COLOR_ACCENT : COLOR_MUTED);
            navigationContainers[i].setSelected(active);
            navigationContainers[i].setContentDescription(navigationItems[i].getText()
                    + (active ? ", selected tab" : " tab"));
            navigationContainers[i].setBackground(rippleRound(
                    active ? COLOR_ACCENT_CONTAINER : Color.TRANSPARENT,
                    withAlpha(COLOR_TEXT, 28), UiTokens.RADIUS_CAPSULE));
            navigationIcons[i].setTint(active ? COLOR_ACCENT : COLOR_MUTED);
            if (switchingTabs && active) {
                animateUnscaledTransition(navigationContainers[i], 280, 0.55f, dp(4), 0.92f);
            }
        }
        selectedDockIndex = selected;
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
        if (!"voice".equals(page) && "voice".equals(currentPage)) finishVoiceConversation();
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
        animateUnscaledTransition(screen, 420, 0f, dp(14), 0.985f);
        FrameLayout.LayoutParams dockParams = new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM);
        pageHost.addView(bottomNavigation, dockParams);
        currentPage = page;
        updateNavigationSelection();
        if (bottomNavigation != null) {
            bottomNavigation.setVisibility("voice".equals(page) ? View.GONE : View.VISIBLE);
        }
        updateDockClearance();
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
        pageContent.setPadding(dp(screenMargin()), dp(UiTokens.SPACE_12),
                dp(screenMargin()), dp(UiTokens.DOCK_CLEARANCE + UiTokens.SPACE_8));
        scroll.addView(pageContent, new ScrollView.LayoutParams(-1, -2));
        page.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        return page;
    }

    private TextView addPageButton(LinearLayout content, String label, Runnable action) {
        TextView button = actionButton(label, COLOR_SURFACE_2, COLOR_TEXT);
        button.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
        button.setMaxLines(3);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(10);
        content.addView(button, params);
        if (action != null) button.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK);
            action.run();
        });
        return button;
    }

    private TextView addPageNote(LinearLayout content, String message) {
        TextView note = text(message, 13, COLOR_MUTED, false);
        note.setPadding(dp(16), dp(14), dp(16), dp(14));
        note.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_MD));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(14);
        content.addView(note, params);
        return note;
    }

    private LinearLayout buildProjectPage() {
        LinearLayout page = createPageShell("Project");
        projectBrowserView = null;
        LinearLayout content = pageContent;
        TextView name = text(projectName, 19, COLOR_TEXT, true);
        name.setPadding(dp(2), dp(4), dp(2), dp(8));
        name.setMaxLines(3);
        name.setEllipsize(android.text.TextUtils.TruncateAt.END);
        content.addView(name, new LinearLayout.LayoutParams(-1, -2));
        String rootDescription = projectWorkspaceBlocked
                ? "A local Project folder is not connected for direct access. Dcode pauses agent and file operations rather than using its app-private workspace as a substitute."
                : (projectTree == null ? "Dcode workspace:\n" : "Agent working directory · selected folder directly:\n")
                        + workspace.getAbsolutePath()
                        + (projectTree == null
                        ? "\n\nChoose a local project folder to make it the actual working directory for agent tools, shell commands, Git, and the built-in editor."
                        : "\n\nAgent reads and writes this folder directly. File edits do not pass through an app-private copy or sync step.");
        addPageNote(content, rootDescription);
        if (!projectRestoreMessage.isEmpty()) addPageNote(content, projectRestoreMessage);
        projectPageStatus = text(projectPageStatusText(),
                12, COLOR_ACCENT, true);
        projectPageStatus.setPadding(dp(2), dp(6), dp(2), dp(12));
        content.addView(projectPageStatus, new LinearLayout.LayoutParams(-1, -2));

        if (pendingProjectTree != null) {
            String pendingName = folderDisplayName(pendingProjectTree);
            addPageNote(content, "Selected local folder: " + pendingName + "\nIt becomes the actual working directory; Dcode will not copy files into it during setup.");
            if (!projectStoragePermissionMissing()) {
                addPageButton(content, "Use this folder directly", this::activatePendingProjectTree);
            } else {
                addPageNote(content, "Grant the required storage permission before connecting this folder.");
            }
            addPageButton(content, "Cancel folder selection", () -> {
                pendingProjectTree = null;
                pendingProjectTreeFlags = 0;
                renderPage("project");
            });
        }
        if (pendingProjectZip != null && !projectWorkspaceBlocked) {
            addPageNote(content, "The selected ZIP will merge into the active project. Files with matching paths are replaced; files not in the ZIP are kept.");
            addPageButton(content, "Merge ZIP into active project", () -> {
                importProject(pendingProjectZip);
            });
            addPageButton(content, "Cancel ZIP import", () -> {
                pendingProjectZip = null;
                renderPage("project");
            });
        }

        if (projectWorkspaceBlocked) {
            if (projectStoragePermissionMissing()) {
                if (Build.VERSION.SDK_INT >= 30) {
                    addPageButton(content, "Grant All files access…", this::openAllFilesAccessSettings);
                } else {
                    addPageButton(content, "Grant read/write storage access…", this::chooseProjectTree);
                }
            } else if (pendingProjectTree == null) {
                addPageButton(content, "Reconnect or choose a local Project folder…", this::chooseProjectTree);
            }
        } else {
            addPageButton(content, "Choose or change project folder…", this::chooseProjectTree);
        }
        if (projectWorkspaceBlocked) {
            addPageNote(content, projectStoragePermissionMissing()
                    ? "Grant storage access, then connect a local Project folder. The app-private workspace is not being used as a substitute."
                    : "Connect a local Project folder to resume agent work and open its files. The app-private workspace is not being used as a substitute.");
        } else {
            addPageButton(content, "Search Project", this::showProjectSearch);
            try {
                ProjectFileBrowserView browser = new ProjectFileBrowserView(this, workspace);
                projectBrowserView = browser;
                LinearLayout.LayoutParams browserParams = new LinearLayout.LayoutParams(-1, dp(440));
                browserParams.bottomMargin = dp(14);
                content.addView(browser, browserParams);
            } catch (Exception error) {
                addPageNote(content, "Could not open the built-in file browser: " + error.getMessage());
            }
            addPageButton(content, "Import project ZIP…", this::chooseProjectZip);
            addPageButton(content, "Export project ZIP…", this::chooseExportLocation);
        }
        addPageButton(content, "Termux shell setup…", this::showTermuxSetup);
        addPageNote(content, "The file browser and Rust agent use the same directory shown above. Termux must be installed and authorized separately for its packages and commands to be available.");
        return page;
    }

    private void showProjectSearch() {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the selected Project folder before searching its files.");
            renderPage("project");
            return;
        }
        if (workspace == null || !workspace.isDirectory()) {
            toast("The active Project folder is unavailable.");
            return;
        }

        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(dp(16), dp(8), dp(16), dp(8));

        EditText input = new EditText(this);
        input.setSingleLine(true);
        input.setTextSize(16);
        input.setTextColor(COLOR_TEXT);
        input.setHintTextColor(COLOR_MUTED);
        input.setHint("Search file names or code");
        input.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        input.setPadding(dp(14), dp(12), dp(14), dp(12));
        input.setBackground(round(COLOR_SURFACE_2, UiTokens.RADIUS_MD));
        panel.addView(input, new LinearLayout.LayoutParams(-1, -2));

        TextView searchStatus = text(
                "Type at least two characters to search the active Project.", 12, COLOR_MUTED, false);
        searchStatus.setPadding(dp(2), dp(8), dp(2), dp(6));
        panel.addView(searchStatus, new LinearLayout.LayoutParams(-1, -2));

        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(false);
        LinearLayout resultRows = new LinearLayout(this);
        resultRows.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(resultRows, new ScrollView.LayoutParams(-1, -2));
        panel.addView(scroll, new LinearLayout.LayoutParams(-1, dp(320)));

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("Search Project")
                .setView(panel)
                .setNegativeButton("Close", null)
                .create();
        dialog.setOnDismissListener(ignored -> {
            projectSearchGeneration++;
            if (projectSearchDebouncer != null) {
                projectSearchHandler.removeCallbacks(projectSearchDebouncer);
                projectSearchDebouncer = null;
            }
        });
        showAnimatedDialog(dialog);

        input.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                scheduleProjectSearch(s.toString(), searchStatus, resultRows, dialog, false);
            }
            @Override public void afterTextChanged(Editable editable) {}
        });
        input.setOnEditorActionListener((view, actionId, event) -> {
            if (actionId != EditorInfo.IME_ACTION_SEARCH) return false;
            scheduleProjectSearch(input.getText().toString(), searchStatus, resultRows, dialog, true);
            Object service = getSystemService(Context.INPUT_METHOD_SERVICE);
            if (service instanceof InputMethodManager) {
                ((InputMethodManager) service).hideSoftInputFromWindow(input.getWindowToken(), 0);
            }
            return true;
        });
        input.requestFocus();
        projectSearchHandler.postDelayed(() -> {
            if (!dialog.isShowing()) return;
            Object service = getSystemService(Context.INPUT_METHOD_SERVICE);
            if (service instanceof InputMethodManager) {
                ((InputMethodManager) service).showSoftInput(input, InputMethodManager.SHOW_IMPLICIT);
            }
        }, 180L);
    }

    private void scheduleProjectSearch(String query, TextView searchStatus, LinearLayout resultRows,
                                       AlertDialog dialog, boolean immediate) {
        long generation = ++projectSearchGeneration;
        if (projectSearchDebouncer != null) projectSearchHandler.removeCallbacks(projectSearchDebouncer);
        String trimmed = query.trim();
        int queryCodePoints = trimmed.codePointCount(0, trimmed.length());
        resultRows.removeAllViews();
        if (queryCodePoints < 2) {
            searchStatus.setText("Type at least two characters to search the active Project.");
            return;
        }
        if (queryCodePoints > 256) {
            searchStatus.setText("Search is limited to 256 characters.");
            return;
        }
        searchStatus.setText("Search starts when you pause typing…");

        projectSearchDebouncer = () -> {
            if (generation != projectSearchGeneration || !dialog.isShowing()) return;
            searchStatus.setText("Searching the Rust Project index…");
            projectSearchWorker.execute(() -> {
                if (generation != projectSearchGeneration || isFinishing() || isDestroyed()) return;
                try {
                    String json = DcodeBridge.nativeSearchProject(workspace.getAbsolutePath(), trimmed, 20);
                    runOnUiThread(() -> {
                        if (generation != projectSearchGeneration || !dialog.isShowing() || isDestroyed()) return;
                        if (json == null || json.startsWith("Dcode error:")) {
                            String error = json == null ? "Search returned no result." : json;
                            searchStatus.setText(error);
                            return;
                        }
                        renderProjectSearchResults(json, searchStatus, resultRows, dialog);
                    });
                } catch (Throwable error) {
                    String message = error.getMessage() == null
                            ? error.getClass().getSimpleName() : error.getMessage();
                    runOnUiThread(() -> {
                        if (generation == projectSearchGeneration && dialog.isShowing() && !isDestroyed()) {
                            searchStatus.setText("Search failed: " + message);
                        }
                    });
                }
            });
        };
        if (immediate) projectSearchHandler.post(projectSearchDebouncer);
        else projectSearchHandler.postDelayed(projectSearchDebouncer, 300L);
    }

    private void renderProjectSearchResults(String json, TextView searchStatus,
                                            LinearLayout resultRows, AlertDialog dialog) {
        resultRows.removeAllViews();
        try {
            JSONArray hits = new JSONArray(json);
            if (hits.length() == 0) {
                searchStatus.setText("No matches in files included by the Project's ignore rules.");
                return;
            }
            searchStatus.setText(hits.length() + " result" + (hits.length() == 1 ? "" : "s")
                    + " · tap a file to open it");
            for (int i = 0; i < hits.length(); i++) {
                JSONObject hit = hits.optJSONObject(i);
                if (hit == null) continue;
                String path = hit.optString("path", "");
                if (path.isEmpty()) continue;
                String snippet = hit.optString("snippet", "");

                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.VERTICAL);
                row.setPadding(dp(12), dp(9), dp(12), dp(9));
                row.setMinimumHeight(dp(60));
                row.setFocusable(true);
                row.setClickable(true);
                row.setBackground(rippleRound(COLOR_SURFACE_2, withAlpha(COLOR_TEXT, 24), UiTokens.RADIUS_SM));

                TextView filePath = text(path, 14, COLOR_ACCENT, true);
                filePath.setMaxLines(1);
                filePath.setEllipsize(android.text.TextUtils.TruncateAt.MIDDLE);
                row.addView(filePath, new LinearLayout.LayoutParams(-1, -2));

                TextView preview = text(snippet.isEmpty() ? "File name match · tap to open" : snippet,
                        12, COLOR_MUTED, false);
                preview.setMaxLines(2);
                preview.setEllipsize(android.text.TextUtils.TruncateAt.END);
                row.addView(preview, new LinearLayout.LayoutParams(-1, -2));
                row.setContentDescription(path + (snippet.isEmpty() ? "" : ". " + snippet)
                        + ". Open file in Project editor.");
                row.setOnClickListener(view -> {
                    dialog.dismiss();
                    ProjectFileBrowserView browser = projectBrowserView;
                    if (browser == null) {
                        toast("The Project browser is no longer available. Reopen the Project page.");
                        return;
                    }
                    try {
                        browser.openRelativeFile(path);
                    } catch (Exception error) {
                        toast("Could not open search result: " + error.getMessage());
                    }
                });
                LinearLayout.LayoutParams rowParams = new LinearLayout.LayoutParams(-1, -2);
                rowParams.bottomMargin = dp(6);
                resultRows.addView(row, rowParams);
            }
        } catch (Exception error) {
            searchStatus.setText("Could not read search results: " + error.getMessage());
        }
    }

    private LinearLayout buildMorePage() {
        LinearLayout page = createPageShell("More");
        LinearLayout content = pageContent;
        addPageNote(content, "Choose a destination. Project files, provider settings, sessions, and server controls live on their own pages.");
        addPageButton(content, "Provider settings", this::showSettings);
        addPageButton(content, "Saved sessions", this::showSessions);
        addPageButton(content, "Termux shell setup", this::showTermuxSetup);
        addPageButton(content, "Server & tunnel", this::showServer);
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
        LinearLayout page = createPageShell("Voice call");
        page.setBackground(new GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM,
                darkPalette
                        ? new int[]{COLOR_BG, COLOR_SURFACE_2}
                        : new int[]{Color.rgb(247, 248, 252), Color.rgb(234, 246, 235)}));
        LinearLayout content = pageContent;
        content.setGravity(Gravity.CENTER_HORIZONTAL);
        content.setPadding(dp(screenMargin()), dp(UiTokens.SPACE_4),
                dp(screenMargin()), dp(UiTokens.SPACE_12));

        if (voiceModeActive) {
            LinearLayout callMeta = new LinearLayout(this);
            callMeta.setGravity(Gravity.CENTER);
            callMeta.setPadding(dp(14), dp(7), dp(14), dp(7));
            callMeta.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_CAPSULE));
            View liveDot = new View(this);
            GradientDrawable liveDotShape = new GradientDrawable();
            liveDotShape.setShape(GradientDrawable.OVAL);
            liveDotShape.setColor(Color.rgb(89, 220, 225));
            liveDot.setBackground(liveDotShape);
            liveDot.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            callMeta.addView(liveDot, new LinearLayout.LayoutParams(dp(8), dp(8)));
            TextView onDevice = text("ON-DEVICE", 10, COLOR_MUTED, true);
            LinearLayout.LayoutParams onDeviceParams = new LinearLayout.LayoutParams(-2, -2);
            onDeviceParams.leftMargin = dp(8);
            callMeta.addView(onDevice, onDeviceParams);
            voiceCallTimer = text(formatVoiceDuration(), 13, COLOR_TEXT, true);
            voiceCallTimer.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
            voiceCallTimer.setContentDescription("Voice call duration " + formatVoiceDuration());
            LinearLayout.LayoutParams timerParams = new LinearLayout.LayoutParams(-2, -2);
            timerParams.leftMargin = dp(12);
            callMeta.addView(voiceCallTimer, timerParams);
            LinearLayout.LayoutParams metaParams = new LinearLayout.LayoutParams(-2, -2);
            metaParams.gravity = Gravity.CENTER_HORIZONTAL;
            metaParams.bottomMargin = dp(14);
            content.addView(callMeta, metaParams);
        }

        int orbSize = voiceOrbSizeDp();
        FrameLayout orbStage = new FrameLayout(this);
        orbStage.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_XL));
        orbStage.setClipChildren(false);
        orbStage.setClipToPadding(false);
        AnimatedOrbView avatar = new AnimatedOrbView(this);
        avatar.setContentDescription("Dcode voice assistant status orb");
        avatar.setState(voiceMuted ? DcodeBridge.VOICE_EVENT_MUTE : voiceCurrentEvent, 0f);
        voiceOrb = avatar;
        orbStage.addView(avatar, new FrameLayout.LayoutParams(
                dp(orbSize), dp(orbSize), Gravity.CENTER));
        LinearLayout.LayoutParams avatarParams = new LinearLayout.LayoutParams(
                responsiveVoiceWidthPx(420), dp(orbSize + 28));
        avatarParams.gravity = Gravity.CENTER_HORIZONTAL;
        avatarParams.topMargin = dp(voiceModeActive ? 2 : 8);
        avatarParams.bottomMargin = dp(14);
        content.addView(orbStage, avatarParams);

        TextView agent = text("Dcode", 21, COLOR_TEXT, true);
        agent.setGravity(Gravity.CENTER);
        content.addView(agent, new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2));
        TextView subtitle = text("Your voice stays on this device", 13, COLOR_MUTED, false);
        subtitle.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams subtitleParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
        subtitleParams.topMargin = dp(4);
        content.addView(subtitle, subtitleParams);

        if (voiceModeActive) {
            LinearLayout meterCard = new LinearLayout(this);
            meterCard.setOrientation(LinearLayout.VERTICAL);
            meterCard.setGravity(Gravity.CENTER_HORIZONTAL);
            meterCard.setPadding(dp(16), dp(10), dp(16), dp(8));
            meterCard.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_LG));
            TextView meterLabel = text("LIVE MICROPHONE LEVEL", 10, COLOR_MUTED, true);
            meterLabel.setGravity(Gravity.CENTER);
            meterCard.addView(meterLabel, new LinearLayout.LayoutParams(-1, -2));
            voiceWaveform = new VoiceWaveformView(this);
            voiceWaveform.setContentDescription("Live microphone level, active only while listening");
            LinearLayout.LayoutParams waveformParams = new LinearLayout.LayoutParams(-1, dp(34));
            waveformParams.topMargin = dp(3);
            meterCard.addView(voiceWaveform, waveformParams);
            LinearLayout.LayoutParams meterParams = new LinearLayout.LayoutParams(
                    responsiveVoiceWidthPx(440), -2);
            meterParams.gravity = Gravity.CENTER_HORIZONTAL;
            meterParams.bottomMargin = dp(12);
            content.addView(meterCard, meterParams);
        }

        if (voiceOfflineUnavailable) {
            voiceStateLabel = text("Offline speech unavailable", 16, COLOR_TEXT, true);
            voiceStateLabel.setGravity(Gravity.CENTER);
            voiceStateLabel.setMaxLines(2);
            LinearLayout.LayoutParams stateParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
            stateParams.topMargin = dp(18);
            content.addView(voiceStateLabel, stateParams);
            voiceStatus = text("This device does not provide Android on-device speech recognition. No online speech service was used. You can continue by typing in chat.", 14, COLOR_MUTED, false);
            voiceStatus.setGravity(Gravity.CENTER);
            voiceStatus.setPadding(dp(16), dp(14), dp(16), dp(14));
            voiceStatus.setBackground(round(COLOR_SURFACE_2, UiTokens.RADIUS_LG));
            LinearLayout.LayoutParams statusParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
            statusParams.gravity = Gravity.CENTER_HORIZONTAL;
            statusParams.topMargin = dp(12);
            statusParams.bottomMargin = dp(14);
            content.addView(voiceStatus, statusParams);
            addCenteredVoiceButton(content, "Return to text chat", () -> {
                voiceOfflineUnavailable = false;
                renderPage("chat");
            });
            return page;
        }

        int displayVoiceEvent = voiceModeActive
                ? (voiceMuted ? DcodeBridge.VOICE_EVENT_MUTE : voiceCurrentEvent)
                : DcodeBridge.VOICE_EVENT_READY;
        LinearLayout stateBadge = voiceStateBadge(
                voiceModeActive ? (voiceMuted ? "Microphone muted" : "Connecting…") : "Call ended",
                displayVoiceEvent);
        LinearLayout.LayoutParams stateParams = new LinearLayout.LayoutParams(-2, -2);
        stateParams.topMargin = dp(18);
        stateParams.gravity = Gravity.CENTER_HORIZONTAL;
        content.addView(stateBadge, stateParams);
        voiceStatus = text(voiceModeActive
                ? "On-device speech only · microphone activates during listening turns."
                : "The microphone is off. Start a new call from the chat composer.", 14, COLOR_MUTED, false);
        voiceStatus.setGravity(Gravity.CENTER);
        voiceStatus.setPadding(dp(18), dp(16), dp(18), dp(16));
        voiceStatus.setLineSpacing(dp(3), 1.04f);
        voiceStatus.setBackground(round(COLOR_SURFACE_2, UiTokens.RADIUS_LG));
        LinearLayout.LayoutParams statusParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
        statusParams.gravity = Gravity.CENTER_HORIZONTAL;
        statusParams.topMargin = dp(12);
        statusParams.bottomMargin = dp(16);
        content.addView(voiceStatus, statusParams);

        if (!voiceModeActive) {
            addCenteredVoiceButton(content, "Return to text chat", () -> renderPage("chat"));
            return page;
        }

        LinearLayout controls = new LinearLayout(this);
        controls.setGravity(Gravity.CENTER);
        voiceMuteButton = actionButton(voiceMuted ? "Unmute mic" : "Mute mic", COLOR_SURFACE_2, COLOR_TEXT);
        voiceMuteButton.setContentDescription(voiceMuted ? "Unmute microphone" : "Mute microphone");
        voiceMuteButton.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        voiceMuteButton.setMaxLines(2);
        voiceMuteButton.setPadding(dp(10), dp(12), dp(10), dp(12));
        voiceMuteButton.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK);
            toggleVoiceMute();
        });
        LinearLayout.LayoutParams muteParams = new LinearLayout.LayoutParams(0, -2, 1);
        muteParams.rightMargin = dp(8);
        controls.addView(voiceMuteButton, muteParams);
        TextView end = actionButton("End call", Color.rgb(218, 77, 83), Color.WHITE);
        end.setContentDescription("End voice call and turn off the microphone");
        end.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK);
            finishVoiceConversation();
            renderPage("chat");
        });
        end.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        end.setMaxLines(2);
        end.setPadding(dp(10), dp(12), dp(10), dp(12));
        controls.addView(end, new LinearLayout.LayoutParams(0, -2, 1));
        LinearLayout.LayoutParams controlsParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
        controlsParams.gravity = Gravity.CENTER_HORIZONTAL;
        controlsParams.topMargin = dp(4);
        content.addView(controls, controlsParams);

        voiceRetryButton = addCenteredVoiceButton(content, "Listen again", this::retryVoiceListening);
        voiceRetryButton.setVisibility(View.GONE);
        TextView privacyNote = text(
                "Speech stays on this device. Only recognized text is sent to your configured model.",
                12, COLOR_MUTED, false);
        privacyNote.setGravity(Gravity.CENTER);
        privacyNote.setPadding(dp(14), dp(12), dp(14), dp(12));
        privacyNote.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_MD));
        LinearLayout.LayoutParams privacyParams = new LinearLayout.LayoutParams(responsiveVoiceWidthPx(440), -2);
        privacyParams.gravity = Gravity.CENTER_HORIZONTAL;
        privacyParams.topMargin = dp(10);
        content.addView(privacyNote, privacyParams);
        return page;
    }

    private TextView addCenteredVoiceButton(LinearLayout content, String label, Runnable action) {
        TextView button = addPageButton(content, label, action);
        LinearLayout.LayoutParams params = (LinearLayout.LayoutParams) button.getLayoutParams();
        params.width = responsiveVoiceWidthPx(360);
        params.gravity = Gravity.CENTER_HORIZONTAL;
        button.setLayoutParams(params);
        return button;
    }

    private LinearLayout voiceStateBadge(String title, int event) {
        LinearLayout badge = new LinearLayout(this);
        badge.setOrientation(LinearLayout.HORIZONTAL);
        badge.setGravity(Gravity.CENTER);
        badge.setPadding(dp(14), dp(9), dp(14), dp(9));
        badge.setBackground(round(COLOR_SURFACE_2, UiTokens.RADIUS_CAPSULE));
        voiceStateIndicator = new View(this);
        voiceStateIndicator.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        LinearLayout.LayoutParams indicatorParams = new LinearLayout.LayoutParams(dp(8), dp(8));
        indicatorParams.rightMargin = dp(8);
        badge.addView(voiceStateIndicator, indicatorParams);
        voiceStateLabel = text(title, 14, voiceStageColor(event), true);
        voiceStateLabel.setGravity(Gravity.CENTER);
        voiceStateLabel.setMaxLines(2);
        badge.addView(voiceStateLabel, new LinearLayout.LayoutParams(-2, -2));
        updateVoiceStateAppearance(event);
        return badge;
    }

    private int voiceStageColor(int event) {
        if (event == DcodeBridge.VOICE_EVENT_LISTEN) return Color.rgb(89, 220, 225);
        if (event == DcodeBridge.VOICE_EVENT_THINK) return Color.rgb(174, 137, 255);
        if (event == DcodeBridge.VOICE_EVENT_SPEAK) return Color.rgb(182, 243, 106);
        if (event == DcodeBridge.VOICE_EVENT_MUTE) return COLOR_MUTED;
        return COLOR_ACCENT;
    }

    private void updateVoiceStateAppearance(int event) {
        int color = voiceStageColor(event);
        if (voiceStateIndicator != null) {
            GradientDrawable dot = new GradientDrawable();
            dot.setShape(GradientDrawable.OVAL);
            dot.setColor(color);
            voiceStateIndicator.setBackground(dot);
        }
        if (voiceStateLabel != null) {
            voiceStateLabel.setTextColor(color);
            voiceStateLabel.setContentDescription("Call state: " + voiceStateLabel.getText());
        }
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
        addPageNote(content, "Optional Project sharing stores only model, endpoint, protocol, and vision model in .dcode/provider.json. API keys and environment-variable references are never exported; the saved Android API key stays encrypted on this device.");
        addPageButton(content, "Export non-secret settings to Project", () -> exportProjectProviderSettings(model, baseUrl, protocol, visionModel));
        addPageButton(content, "Import non-secret settings from Project", () -> importProjectProviderSettings(model, baseUrl, protocol, visionModel, clearKey));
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
        }
        if (action == 7) getPreferences(MODE_PRIVATE).edit().putString("server_password", password).apply();
        runServerAction(action, password, port);
    }

    private void showTermuxSetup() {
        String setup = "Dcode sends approved shell commands to the official Termux app through RUN_COMMAND (Termux 0.109 or newer). Install Termux (package com.termux), then:\n\n"
                + "1. Give Termux “Manage all files” access and run `termux-setup-storage` once.\n"
                + "2. In Termux, set `allow-external-apps=true` in `~/.termux/termux.properties`, then restart Termux.\n"
                + "3. Install Python in Termux with `pkg install python`; Dcode uses its bundled helper for long-lived processes and LSP/MCP stdio.\n"
                + "4. In Dcode App info → Permissions → Additional permissions, allow “Run commands in Termux environment”.\n"
                + "5. Grant Dcode “Manage all files” access too, so its Rust file tools and built-in editor share the selected local project folder.\n\n"
                + "Dcode installs the helper under Termux's private home when first needed and starts it on demand over an authenticated loopback connection. Command approvals remain in Dcode; commands use the exact selected Project path, with no app-private fallback. Cloud document providers and protected Android/data or Android/obb folders are not supported. Device-specific helper, loopback, permission, and path behavior still needs validation on a real Android device with Termux.";
        new AlertDialog.Builder(this)
                .setTitle("Termux shell setup")
                .setMessage(setup)
                .setPositiveButton("Dcode app settings", (dialog, which) -> openDcodeAppSettings())
                .setNeutralButton("Open Termux", (dialog, which) -> openTermuxApp())
                .setNegativeButton("Close", null)
                .show();
    }

    private void openDcodeAppSettings() {
        Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.parse("package:" + getPackageName()));
        try { startActivity(intent); }
        catch (Exception error) { toast("Could not open Dcode app settings."); }
    }

    private void openTermuxApp() {
        Intent launch = getPackageManager().getLaunchIntentForPackage("com.termux");
        if (launch == null) {
            toast("Install the official Termux app first.");
            return;
        }
        try { startActivity(launch); }
        catch (Exception error) { toast("Could not open Termux."); }
    }

    private TextView actionButton(String label, int background, int foreground) {
        TextView view = text(label, 14, foreground, true);
        view.setGravity(Gravity.CENTER);
        view.setMaxLines(3);
        view.setEllipsize(android.text.TextUtils.TruncateAt.END);
        view.setPadding(dp(UiTokens.SPACE_16), dp(UiTokens.SPACE_12),
                dp(UiTokens.SPACE_16), dp(UiTokens.SPACE_12));
        view.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        view.setMinimumHeight(dp(UiTokens.TOUCH_TARGET));
        view.setMinWidth(dp(UiTokens.TOUCH_TARGET));
        view.setMinimumWidth(dp(UiTokens.TOUCH_TARGET));
        view.setContentDescription(label);
        view.setFocusable(true);
        view.setBackground(rippleRound(background, withAlpha(foreground, 24), UiTokens.RADIUS_SM));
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

    private GradientDrawable glassSurface(int radiusDp) {
        boolean highContrast = Settings.Secure.getInt(getContentResolver(),
                "high_text_contrast_enabled", 0) == 1;
        boolean solidFallback = Build.VERSION.SDK_INT < 31
                || highContrast;
        int fill = solidFallback
                ? (darkPalette ? COLOR_SURFACE : COLOR_SURFACE_2)
                : (darkPalette ? Color.argb(222, 20, 25, 31) : Color.argb(232, 255, 255, 255));
        int rim = withAlpha(COLOR_TEXT, solidFallback ? 56 : (darkPalette ? 36 : 32));
        GradientDrawable shape = round(fill, radiusDp);
        shape.setStroke(dp(1), rim);
        return shape;
    }

    private android.graphics.drawable.Drawable rippleRound(int color, int rippleColor, int radiusDp) {
        return new RippleDrawable(ColorStateList.valueOf(rippleColor), round(color, radiusDp), null);
    }

    private int withAlpha(int color, int alpha) {
        return Color.argb(alpha, Color.red(color), Color.green(color), Color.blue(color));
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private int screenMargin() {
        int widthDp = getResources().getConfiguration().screenWidthDp;
        if (widthDp >= 840) return 48;
        if (widthDp >= 600) return 32;
        return widthDp >= UiTokens.LARGE_WIDTH_DP
                ? UiTokens.SCREEN_MARGIN_LARGE : UiTokens.SCREEN_MARGIN;
    }

    private int responsiveVoiceWidthPx(int preferredWidthDp) {
        int screenWidthDp = getResources().getConfiguration().screenWidthDp;
        int availableWidthDp = screenWidthDp > 0
                ? Math.max(120, screenWidthDp - 2 * screenMargin()) : preferredWidthDp;
        return dp(Math.min(preferredWidthDp, availableWidthDp));
    }

    private int voiceOrbSizeDp() {
        Configuration configuration = getResources().getConfiguration();
        int availableWidthDp = configuration.screenWidthDp > 0
                ? configuration.screenWidthDp - 2 * screenMargin() - 32 : 176;
        int availableHeightDp = configuration.screenHeightDp > 0
                ? Math.max(128, configuration.screenHeightDp / 4) : 176;
        return Math.max(120, Math.min(176, Math.min(
                Math.max(120, availableWidthDp), availableHeightDp)));
    }

    private void updateDockClearance() {
        int margin = dp(screenMargin());
        boolean dockVisible = bottomNavigation != null && bottomNavigation.getVisibility() == View.VISIBLE;
        int dockHeight = dockVisible ? bottomNavigation.getHeight() : 0;
        int rootBottom = keyboardVisible ? dp(UiTokens.SPACE_8) : dp(UiTokens.DOCK_CLEARANCE);
        if (!keyboardVisible && dockHeight > 0) rootBottom = Math.max(rootBottom, dockHeight + dp(UiTokens.SPACE_16));
        if (root != null) {
            root.setPadding(margin, dp(UiTokens.SPACE_8), margin, rootBottom);
        }
        if (pageContent != null) {
            int pageBottom = keyboardVisible || "voice".equals(currentPage)
                    ? dp(UiTokens.SPACE_20) : dp(UiTokens.DOCK_CLEARANCE + UiTokens.SPACE_8);
            if (!keyboardVisible && dockHeight > 0) pageBottom = Math.max(pageBottom, dockHeight + dp(UiTokens.SPACE_16));
            pageContent.setPadding(margin, dp(UiTokens.SPACE_12), margin, pageBottom);
        }
    }

    private final class VoiceWaveformView extends View {
        private final Paint waveformPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private float level;

        VoiceWaveformView(Context context) {
            super(context);
            waveformPaint.setStyle(Paint.Style.FILL);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void setLevel(float nextLevel) {
            level = Math.max(0f, Math.min(1f, nextLevel));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            float density = getResources().getDisplayMetrics().density;
            float barWidth = 3f * density;
            float gap = 4f * density;
            float[] profile = {0.30f, 0.48f, 0.68f, 0.86f, 1f, 0.86f, 0.68f, 0.48f, 0.30f};
            float totalWidth = profile.length * barWidth + (profile.length - 1) * gap;
            float left = (getWidth() - totalWidth) / 2f;
            float centerY = getHeight() / 2f;
            float maxHeight = getHeight() * 0.9f;
            waveformPaint.setColor(withAlpha(COLOR_ACCENT, level > 0.02f ? 255 : 105));
            for (int i = 0; i < profile.length; i++) {
                float height = Math.max(2f * density, maxHeight * profile[i] * (0.12f + 0.88f * level));
                float x = left + i * (barWidth + gap);
                canvas.drawRoundRect(x, centerY - height / 2f, x + barWidth, centerY + height / 2f,
                        barWidth / 2f, barWidth / 2f, waveformPaint);
            }
        }
    }

    private static final class LineIconView extends View {
        private final String name;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private int tint = Color.BLACK;

        LineIconView(Context context, String name) {
            super(context);
            this.name = name;
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void setTint(int color) {
            tint = color;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            float scale = Math.min(getWidth(), getHeight()) / 24f;
            if (scale <= 0f) return;
            canvas.save();
            canvas.translate((getWidth() - 24f * scale) / 2f, (getHeight() - 24f * scale) / 2f);
            canvas.scale(scale, scale);
            paint.setColor(tint);
            paint.setStrokeWidth(1.8f);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeJoin(Paint.Join.ROUND);
            paint.setStyle(Paint.Style.STROKE);
            switch (name) {
                case "menu":
                    canvas.drawLine(4, 6, 20, 6, paint);
                    canvas.drawLine(4, 12, 20, 12, paint);
                    canvas.drawLine(4, 18, 20, 18, paint);
                    break;
                case "chat": {
                    canvas.drawRoundRect(new RectF(3, 4, 21, 18), 4, 4, paint);
                    Path tail = new Path();
                    tail.moveTo(8, 18);
                    tail.lineTo(6, 21);
                    tail.lineTo(12, 18);
                    canvas.drawPath(tail, paint);
                    break;
                }
                case "folder": {
                    Path folder = new Path();
                    folder.moveTo(3, 7);
                    folder.lineTo(9, 7);
                    folder.lineTo(11, 9);
                    folder.lineTo(21, 9);
                    folder.lineTo(20, 19);
                    folder.lineTo(4, 19);
                    folder.close();
                    canvas.drawPath(folder, paint);
                    break;
                }
                case "compose":
                    canvas.drawRoundRect(new RectF(4, 4, 17, 20), 2, 2, paint);
                    canvas.drawLine(8, 9, 13, 9, paint);
                    canvas.drawLine(8, 13, 12, 13, paint);
                    canvas.drawLine(12, 18, 20, 10, paint);
                    canvas.drawLine(18, 8, 21, 11, paint);
                    break;
                case "image":
                    canvas.drawRoundRect(new RectF(3, 4, 21, 20), 3, 3, paint);
                    canvas.drawCircle(15.5f, 9, 1.8f, paint);
                    canvas.drawLine(5, 17, 10, 12, paint);
                    canvas.drawLine(10, 12, 14, 16, paint);
                    canvas.drawLine(14, 16, 17, 13, paint);
                    canvas.drawLine(17, 13, 20, 16, paint);
                    break;
                case "attach": {
                    Path clip = new Path();
                    clip.moveTo(8, 12);
                    clip.lineTo(14, 6);
                    clip.cubicTo(16, 4, 20, 7, 18, 9);
                    clip.lineTo(10, 17);
                    clip.cubicTo(6, 21, 2, 16, 6, 12);
                    clip.lineTo(13, 5);
                    canvas.drawPath(clip, paint);
                    break;
                }
                case "call": {
                    Path handset = new Path();
                    handset.moveTo(20.01f, 15.38f);
                    handset.cubicTo(18.78f, 15.38f, 17.59f, 15.18f, 16.48f, 14.82f);
                    handset.cubicTo(16.13f, 14.70f, 15.74f, 14.79f, 15.47f, 15.06f);
                    handset.lineTo(13.90f, 17.03f);
                    handset.cubicTo(11.37f, 15.73f, 9.27f, 13.63f, 7.97f, 11.10f);
                    handset.lineTo(9.92f, 9.54f);
                    handset.cubicTo(10.19f, 9.27f, 10.28f, 8.88f, 10.16f, 8.53f);
                    handset.cubicTo(9.80f, 7.42f, 9.60f, 6.23f, 9.60f, 5.00f);
                    handset.cubicTo(9.60f, 4.45f, 9.15f, 4.00f, 8.60f, 4.00f);
                    handset.lineTo(4.02f, 4.00f);
                    handset.cubicTo(3.47f, 4.00f, 3.02f, 4.45f, 3.02f, 5.00f);
                    handset.cubicTo(3.02f, 14.39f, 10.63f, 22.00f, 20.02f, 22.00f);
                    handset.cubicTo(20.57f, 22.00f, 21.02f, 21.55f, 21.02f, 21.00f);
                    handset.lineTo(21.02f, 16.38f);
                    handset.cubicTo(21.02f, 15.83f, 20.57f, 15.38f, 20.01f, 15.38f);
                    handset.close();
                    paint.setStyle(Paint.Style.FILL);
                    canvas.drawPath(handset, paint);
                    break;
                }
                case "idea":
                    canvas.drawCircle(12, 9, 5, paint);
                    canvas.drawLine(9, 14, 9, 17, paint);
                    canvas.drawLine(15, 14, 15, 17, paint);
                    canvas.drawLine(9, 17, 15, 17, paint);
                    canvas.drawLine(10, 20, 14, 20, paint);
                    break;
                case "bug":
                    canvas.drawCircle(12, 6, 2.5f, paint);
                    canvas.drawRoundRect(new RectF(8, 9, 16, 19), 4, 4, paint);
                    canvas.drawLine(8, 11, 4, 9, paint);
                    canvas.drawLine(16, 11, 20, 9, paint);
                    canvas.drawLine(8, 15, 4, 15, paint);
                    canvas.drawLine(16, 15, 20, 15, paint);
                    canvas.drawLine(8, 18, 5, 20, paint);
                    canvas.drawLine(16, 18, 19, 20, paint);
                    break;
                case "more":
                    paint.setStyle(Paint.Style.FILL);
                    canvas.drawCircle(5, 12, 1.6f, paint);
                    canvas.drawCircle(12, 12, 1.6f, paint);
                    canvas.drawCircle(19, 12, 1.6f, paint);
                    break;
                default:
                    canvas.drawLine(5, 12, 19, 12, paint);
                    canvas.drawLine(12, 5, 12, 19, paint);
                    break;
            }
            canvas.restore();
        }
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
        long previousSessionId = sessionId;
        closeSession();
        if (TranscriptSessionPolicy.nativeSessionChanged(previousSessionId, sessionId)
                && messages != null && emptyState != null) {
            resetConversation();
        }
        if (projectWorkspaceBlocked) {
            sessionId = 0;
            setStatusMessage("PROJECT ACCESS REQUIRED");
            return;
        }
        try {
            String model = getPreferences(MODE_PRIVATE).getString("model", "gpt-4o-mini");
            String baseUrl = getPreferences(MODE_PRIVATE).getString("base_url", "https://api.openai.com/v1");
            String protocol = getPreferences(MODE_PRIVATE).getString("protocol", "openai");
            String visionModel = getPreferences(MODE_PRIVATE).getString("vision_model", "");
            String apiKey = SecretStore.read(this);
            sessionId = DcodeBridge.nativeCreateSession(
                    workspace.getAbsolutePath(), model, baseUrl, apiKey, protocol, visionModel, this);
            setStatusMessage("");
        } catch (Throwable error) {
            sessionId = 0;
            setStatusMessage("ENGINE UNAVAILABLE");
            Toast.makeText(this, "Could not start dcode: " + error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void closeSession() {
        sessionGeneration++;
        if (sessionId != 0) {
            try {
                DcodeBridge.nativeCloseSession(sessionId);
            } catch (Throwable ignored) {
            }
            sessionId = 0;
        }
    }

    private void sendPrompt() {
        if (projectWorkspaceBlocked) {
            speakNextResponse = false;
            Toast.makeText(this, "Reconnect the previously selected Project folder before asking Dcode to work.", Toast.LENGTH_LONG).show();
            if (!voiceModeActive) renderPage("project");
            return;
        }
        if (busy || projectOperation) {
            speakNextResponse = false;
            if (voiceModeActive) toast("Wait for the current response before speaking again.");
            else if (projectOperation) toast("Wait for the current file operation to finish.");
            return;
        }
        String prompt = AttachmentPrompt.forUserInput(promptInput.getText().toString());
        ArrayList<File> attachedImages = new ArrayList<>(pendingImageAttachments);
        if (prompt.isEmpty() && attachedImages.isEmpty()) {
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
        ArrayList<String> imageNames = new ArrayList<>();
        for (File image : attachedImages) {
            if (image.isFile()) imageNames.add(image.getName());
        }
        String enginePrompt = AttachmentPrompt.withImageMarkers(prompt, imageNames);
        if (enginePrompt.trim().isEmpty()) return;
        promptInput.setText("");
        pendingImageAttachments.clear();
        renderAttachmentTray();
        appendMessage("YOU", prompt, true, attachedImages);
        showThinkingIndicator();
        busy = true;
        promptInput.setEnabled(false);
        setComposerProcessing(true);
        long activeSession = sessionId;
        long submittedVoiceCall = voiceCallGeneration;
        long submittedConversation = conversationGeneration.current();
        worker.execute(() -> {
            String response;
            try {
                response = DcodeBridge.nativePrompt(activeSession, enginePrompt, this);
                if (response == null || response.trim().isEmpty()) {
                    response = "No response returned.";
                }
            } catch (Throwable error) {
                response = "Dcode error: " + error.getMessage();
            }
            String finalResponse = response;
            runOnUiThread(() -> {
                if (isFinishing() || !conversationGeneration.isCurrent(submittedConversation)) {
                    return;
                }
                removeThinkingIndicator();
                appendMessage("DCODE", finalResponse, false);
                busy = false;
                promptInput.setEnabled(true);
                setComposerProcessing(false);
                setStatusMessage("");
                boolean shouldSpeak = speakNextResponse;
                speakNextResponse = false;
                boolean sameVoiceCall = voiceModeActive && voiceCallGeneration == submittedVoiceCall;
                if (shouldSpeak && sameVoiceCall && !voiceMuted && localVoiceChat != null) {
                    setVoiceStage(DcodeBridge.VOICE_EVENT_THINK, "Thinking", "Model reply received; preparing offline speech output…");
                    localVoiceChat.speak(finalResponse);
                } else if (sameVoiceCall && !voiceMuted) {
                    startVoiceListening();
                } else if (!voiceModeActive) {
                    promptInput.requestFocus();
                    ((InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE))
                            .showSoftInput(promptInput, InputMethodManager.SHOW_IMPLICIT);
                }
            });
        });
    }

    private void startVoiceConversation() {
        if (voiceModeActive) return;
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before starting agent voice work.");
            renderPage("project");
            return;
        }
        if (busy || projectOperation) {
            toast("Wait for the current Dcode operation before starting a voice call.");
            return;
        }
        voiceOfflineUnavailable = !LocalVoiceChat.isOfflineRecognitionAvailable(this);
        if (voiceOfflineUnavailable) {
            navigateToPage("voice");
            return;
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            voiceStartPending = true;
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_RECORD_AUDIO);
            return;
        }
        openVoicePanel();
    }

    private void openVoicePanel() {
        if (voiceModeActive) return;
        if (!LocalVoiceChat.isOfflineRecognitionAvailable(this)) {
            voiceOfflineUnavailable = true;
            navigateToPage("voice");
            return;
        }
        voiceOfflineUnavailable = false;
        voiceModeActive = true;
        voiceMuted = false;
        voiceCallStartedAtElapsedMs = SystemClock.elapsedRealtime();
        final long activeVoiceCall = ++voiceCallGeneration;
        voiceCurrentEvent = DcodeBridge.VOICE_EVENT_START;
        DcodeBridge.nativeVoiceCallTransition(DcodeBridge.VOICE_EVENT_START);
        navigateToPage("voice");
        startVoiceTimer();
        localVoiceChat = new LocalVoiceChat(this, new LocalVoiceChat.Listener() {
            @Override public void onStatus(String message) {
                runOnUiThread(() -> {
                    if (voiceCallGeneration == activeVoiceCall) handleLocalVoiceStatus(message);
                });
            }
            @Override public void onAudioLevel(float rmsdB) {
                runOnUiThread(() -> {
                    if (voiceCallGeneration != activeVoiceCall || !voiceModeActive || voiceMuted) return;
                    if (voiceWaveform != null && voiceCurrentEvent == DcodeBridge.VOICE_EVENT_LISTEN) {
                        float level = Math.max(0f, Math.min(1f, (rmsdB + 2f) / 14f));
                        voiceWaveform.setLevel(level);
                        if (voiceOrb != null) voiceOrb.setAudioLevel(level);
                    }
                });
            }
            @Override public void onTranscript(String transcript) {
                runOnUiThread(() -> {
                    if (voiceCallGeneration != activeVoiceCall || !voiceModeActive || isFinishing()) return;
                    if (voiceMuted) {
                        if (voiceStatus != null) voiceStatus.setText("Microphone was muted before the transcript was sent. Unmute to continue.");
                        return;
                    }
                    setVoiceStage(DcodeBridge.VOICE_EVENT_THINK, "Thinking", "Speech recognized on-device. Sending only its text to the configured model…");
                    promptInput.setText(transcript);
                    speakNextResponse = true;
                    sendPrompt();
                });
            }
            @Override public void onRecognitionError(int error) {
                runOnUiThread(() -> {
                    if (voiceCallGeneration == activeVoiceCall) handleLocalVoiceRecognitionError(error, activeVoiceCall);
                });
            }
            @Override public void onSpeechCompleted() {
                runOnUiThread(() -> {
                    if (voiceCallGeneration == activeVoiceCall && voiceModeActive && !voiceMuted && !busy) {
                        startVoiceListening();
                    }
                });
            }
        });
        localVoiceChat.prepare();
        startVoiceListening();
    }

    private void startVoiceListening() {
        cancelVoiceRetry();
        if (!voiceModeActive || voiceMuted || busy || localVoiceChat == null) return;
        setVoiceStage(DcodeBridge.VOICE_EVENT_LISTEN, "Listening", "On-device recognition is active. The microphone turns off when this listening turn ends.");
        localVoiceChat.listenOnce();
    }

    private void retryVoiceListening() {
        cancelVoiceRetry();
        if (!voiceModeActive || voiceMuted || busy || localVoiceChat == null) return;
        DcodeBridge.nativeVoiceCallTransition(DcodeBridge.VOICE_EVENT_RETRY);
        startVoiceListening();
    }

    private void handleLocalVoiceRecognitionError(int error, long activeVoiceCall) {
        if (!voiceModeActive || voiceMuted || voiceCallGeneration != activeVoiceCall) return;
        if (error == SpeechRecognizer.ERROR_NO_MATCH) {
            long delayMs = DcodeBridge.nativeVoiceCallNoMatchRetryDelayMs();
            if (delayMs >= 0) {
                setVoiceStage(DcodeBridge.VOICE_EVENT_READY, "Trying again…",
                        "I didn't catch that. I'll listen again in " + delayMs + " ms, up to three tries. Speech stays on this device.");
                scheduleVoiceRetry(delayMs, activeVoiceCall);
            } else {
                setVoiceStage(DcodeBridge.VOICE_EVENT_READY, "Listening paused",
                        "I didn't catch that. Tap Listen again and try a short phrase. No online speech fallback is used.");
            }
            return;
        }

        String detail = error == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS
                ? "Android couldn't access the microphone. Check microphone permission, then tap Listen again."
                : "I couldn't finish on-device speech recognition (code " + error
                        + "). Check the device's offline speech service and tap Listen again. No cloud speech is used.";
        setVoiceStage(DcodeBridge.VOICE_EVENT_READY, "Listening paused", detail);
    }

    private void scheduleVoiceRetry(long delayMs, long activeVoiceCall) {
        cancelVoiceRetry();
        Runnable retry = new Runnable() {
            @Override public void run() {
                if (voiceRetryRunnable == this) voiceRetryRunnable = null;
                if (voiceCallGeneration != activeVoiceCall || !voiceModeActive || voiceMuted || busy) return;
                startVoiceListening();
            }
        };
        voiceRetryRunnable = retry;
        voiceRetryHandler.postDelayed(retry, delayMs);
    }

    private void cancelVoiceRetry() {
        if (voiceRetryRunnable != null) {
            voiceRetryHandler.removeCallbacks(voiceRetryRunnable);
            voiceRetryRunnable = null;
        }
    }

    private String formatVoiceDuration() {
        long elapsedSeconds = Math.max(0, SystemClock.elapsedRealtime() - voiceCallStartedAtElapsedMs) / 1000;
        long minutes = elapsedSeconds / 60;
        long seconds = elapsedSeconds % 60;
        return String.format(java.util.Locale.ROOT, "%02d:%02d", minutes, seconds);
    }

    private void startVoiceTimer() {
        if (voiceTimerRunnable != null) voiceTimerHandler.removeCallbacks(voiceTimerRunnable);
        voiceTimerRunnable = new Runnable() {
            @Override public void run() {
                if (!voiceModeActive) return;
                if (voiceCallTimer != null) {
                    String duration = formatVoiceDuration();
                    voiceCallTimer.setText(duration);
                    voiceCallTimer.setContentDescription("Voice call duration " + duration);
                }
                voiceTimerHandler.postDelayed(this, 1000);
            }
        };
        voiceTimerRunnable.run();
    }

    private void setVoiceStage(int event, String title, String detail) {
        if (!voiceModeActive) return;
        voiceCurrentEvent = event;
        DcodeBridge.nativeVoiceCallTransition(event);
        if (event != DcodeBridge.VOICE_EVENT_LISTEN && voiceWaveform != null) {
            voiceWaveform.setLevel(0f);
        }
        if (voiceOrb != null) voiceOrb.setState(event, 0f);
        if (voiceStateLabel != null) voiceStateLabel.setText(title);
        updateVoiceStateAppearance(event);
        if (voiceStatus != null) voiceStatus.setText(detail);
        if (voiceRetryButton != null) {
            voiceRetryButton.setVisibility("Listening paused".equals(title) && !voiceMuted ? View.VISIBLE : View.GONE);
        }
    }

    private void handleLocalVoiceStatus(String message) {
        if (!voiceModeActive || message == null) return;
        if (message.startsWith("Listening now") || message.startsWith("Starting on-device recognizer")) {
            if (!voiceMuted) setVoiceStage(DcodeBridge.VOICE_EVENT_LISTEN, "Listening", "On-device recognition is active. The microphone turns off when this listening turn ends.");
            return;
        }
        if (message.startsWith("Finishing on-device transcription")) {
            setVoiceStage(DcodeBridge.VOICE_EVENT_THINK, "Thinking", "Transcribing on this device. The microphone is off.");
            return;
        }
        if (message.startsWith("Speaking with")) {
            setVoiceStage(DcodeBridge.VOICE_EVENT_SPEAK, "Speaking", "Offline voice output is playing. The microphone is off.");
            return;
        }
        if (message.startsWith("Offline recognition paused")
                || message.startsWith("No speech was recognized")
                || message.startsWith("Could not start the on-device recognizer")
                || message.startsWith("On-device speech recognition is unavailable")) {
            if (voiceMuted) return;
            setVoiceStage(DcodeBridge.VOICE_EVENT_READY, "Listening paused",
                    "I couldn't start local speech recognition. Check the offline speech service and tap Listen again. " + message);
            return;
        }
        if (voiceStatus != null) voiceStatus.setText(message);
    }

    private void toggleVoiceMute() {
        if (!voiceModeActive) return;
        voiceMuted = !voiceMuted;
        if (voiceMuteButton != null) {
            voiceMuteButton.setText(voiceMuted ? "Unmute mic" : "Mute mic");
            voiceMuteButton.setContentDescription(voiceMuted ? "Unmute microphone" : "Mute microphone");
        }
        if (voiceMuted) {
            cancelVoiceRetry();
            if (voiceWaveform != null) voiceWaveform.setLevel(0f);
            if (voiceOrb != null) voiceOrb.setState(DcodeBridge.VOICE_EVENT_MUTE, 0f);
            DcodeBridge.nativeVoiceCallTransition(DcodeBridge.VOICE_EVENT_MUTE);
            voiceCurrentEvent = DcodeBridge.VOICE_EVENT_MUTE;
            if (localVoiceChat != null) {
                localVoiceChat.stopListening();
                localVoiceChat.stopSpeech();
            }
            if (voiceStateLabel != null) voiceStateLabel.setText("Microphone muted");
            updateVoiceStateAppearance(DcodeBridge.VOICE_EVENT_MUTE);
            if (voiceStatus != null) voiceStatus.setText("Microphone is off. Tap Unmute mic to resume on-device listening.");
            if (voiceRetryButton != null) voiceRetryButton.setVisibility(View.GONE);
        } else {
            DcodeBridge.nativeVoiceCallTransition(DcodeBridge.VOICE_EVENT_UNMUTE);
            if (busy) {
                setVoiceStage(DcodeBridge.VOICE_EVENT_THINK, "Thinking",
                        "Microphone is off while Dcode finishes this reply.");
            } else if (localVoiceChat != null && localVoiceChat.isSpeaking()) {
                setVoiceStage(DcodeBridge.VOICE_EVENT_SPEAK, "Speaking",
                        "Offline voice output is playing. The microphone is off.");
            } else {
                startVoiceListening();
            }
        }
    }

    private void finishVoiceConversation() {
        cancelVoiceRetry();
        if (voiceTimerRunnable != null) {
            voiceTimerHandler.removeCallbacks(voiceTimerRunnable);
            voiceTimerRunnable = null;
        }
        if (voiceModeActive) DcodeBridge.nativeVoiceCallTransition(DcodeBridge.VOICE_EVENT_END);
        voiceCallGeneration++;
        voiceModeActive = false;
        voiceMuted = false;
        voiceStartPending = false;
        speakNextResponse = false;
        if (localVoiceChat != null) {
            localVoiceChat.close();
            localVoiceChat = null;
        }
        voiceStatus = null;
        voiceStateLabel = null;
        voiceStateIndicator = null;
        voiceCallTimer = null;
        voiceMuteButton = null;
        voiceRetryButton = null;
        voiceWaveform = null;
        voiceOrb = null;
        voiceDialog = null;
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQUEST_RECORD_AUDIO) {
            boolean shouldStart = voiceStartPending;
            voiceStartPending = false;
            if (shouldStart && grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
                openVoicePanel();
            } else {
                toast("Microphone permission was not granted. Dcode did not start listening.");
            }
        } else if (requestCode == REQUEST_LEGACY_STORAGE) {
            boolean granted = grantResults.length >= 2
                    && grantResults[0] == PackageManager.PERMISSION_GRANTED
                    && grantResults[1] == PackageManager.PERMISSION_GRANTED;
            if (granted) chooseProjectTree();
            else {
                if (shouldBlockLocalProject(hasConfiguredLocalProject(), projectWorkspaceBlocked)) {
                    blockUnavailableProject(getPreferences(MODE_PRIVATE),
                            "Read and write storage access was denied. Grant it, then choose a local Project folder; Dcode will not substitute its app-private workspace.");
                    renderPage("project");
                }
                toast("Grant storage access to connect a local Project folder.");
            }
        }
    }

    private void showThinkingIndicator() {
        if (messages == null || thinkingIndicator != null) return;
        if (emptyState != null && emptyState.getParent() == messages) messages.removeView(emptyState);
        messages.setGravity(Gravity.TOP);
        LinearLayout entry = new LinearLayout(this);
        entry.setOrientation(LinearLayout.VERTICAL);
        entry.setContentDescription("Dcode request status: Starting the request…");
        entry.setFocusable(true);
        entry.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        TextView label = text("DCODE", 10, COLOR_MUTED, true);
        label.setGravity(Gravity.CENTER_VERTICAL);
        entry.addView(label, new LinearLayout.LayoutParams(-1, dp(28)));
        LinearLayout bubble = new LinearLayout(this);
        bubble.setOrientation(LinearLayout.HORIZONTAL);
        bubble.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
        bubble.setPadding(dp(14), dp(10), dp(14), dp(10));
        bubble.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_MD));
        AnimatedOrbView orb = new AnimatedOrbView(this);
        orb.setState(DcodeBridge.VOICE_EVENT_THINK, 0f);
        bubble.addView(orb, new LinearLayout.LayoutParams(dp(54), dp(54)));
        thinkingStatusLabel = text("Starting the request…", 14, COLOR_TEXT, false);
        thinkingStatusLabel.setGravity(Gravity.CENTER_VERTICAL);
        thinkingStatusLabel.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        LinearLayout.LayoutParams workingParams = new LinearLayout.LayoutParams(-2, -2);
        workingParams.leftMargin = dp(10);
        bubble.addView(thinkingStatusLabel, workingParams);
        entry.addView(bubble, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(10);
        messages.addView(entry, params);
        thinkingIndicator = entry;
        animateUnscaledTransition(entry, 300, 0f, dp(10), 0.98f);
        scrollChatToBottom();
    }

    private void removeThinkingIndicator() {
        if (thinkingIndicator == null) return;
        View indicator = thinkingIndicator;
        thinkingIndicator = null;
        thinkingStatusLabel = null;
        if (messages != null && indicator.getParent() == messages) messages.removeView(indicator);
    }

    private void setComposerProcessing(boolean processing) {
        if (sendButton == null) return;
        sendButton.setText(processing ? "" : "↑");
        sendButton.setContentDescription(processing
                ? "Dcode response in progress" : "Send message");
        sendButton.setEnabled(!processing);
        sendButton.setAlpha(processing ? 0.88f : 1f);
        if (sendProgressDots != null) {
            sendProgressDots.setVisibility(processing ? View.VISIBLE : View.GONE);
        }
    }

    private final class AnimatedDotsView extends View {
        private final Paint dotsPaint = new Paint(Paint.ANTI_ALIAS_FLAG);

        AnimatedDotsView(Context context) {
            super(context);
            dotsPaint.setColor(COLOR_ACCENT);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            setClickable(false);
            setFocusable(false);
        }

        void setDotColor(int color) {
            dotsPaint.setColor(color);
            invalidate();
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            float density = getResources().getDisplayMetrics().density;
            float spacing = 14f * density;
            float baseRadius = 3f * density;
            float firstX = (getWidth() - spacing * 2f) / 2f;
            float centerY = getHeight() / 2f;
            float cycle = (SystemClock.uptimeMillis() % 1050L) / 1050f;
            for (int i = 0; i < 3; i++) {
                float pulse = (float) ((Math.sin((cycle * Math.PI * 2d) - i * 1.45d) + 1d) / 2d);
                dotsPaint.setAlpha((int) (100 + 155 * pulse));
                float radius = baseRadius * (0.78f + 0.42f * pulse);
                canvas.drawCircle(firstX + i * spacing, centerY, radius, dotsPaint);
            }
            if (isAttachedToWindow() && getVisibility() == View.VISIBLE) {
                postInvalidateOnAnimation();
            }
        }
    }

    private final class AnimatedOrbView extends View {
        private final Paint glowPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint corePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ringPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint particlePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint letterPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private int state = DcodeBridge.VOICE_EVENT_READY;
        private int orbColor = COLOR_ACCENT;
        private float audioLevel;
        private RadialGradient glowGradient;
        private RadialGradient coreGradient;

        AnimatedOrbView(Context context) {
            super(context);
            ringPaint.setStyle(Paint.Style.STROKE);
            ringPaint.setStrokeCap(Paint.Cap.ROUND);
            letterPaint.setTypeface(Typeface.DEFAULT_BOLD);
            letterPaint.setTextAlign(Paint.Align.CENTER);
            setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void setState(int nextState, float level) {
            state = nextState;
            audioLevel = Math.max(0f, Math.min(1f, level));
            if (state == DcodeBridge.VOICE_EVENT_LISTEN) orbColor = Color.rgb(89, 220, 225);
            else if (state == DcodeBridge.VOICE_EVENT_THINK) orbColor = Color.rgb(174, 137, 255);
            else if (state == DcodeBridge.VOICE_EVENT_SPEAK) orbColor = Color.rgb(182, 243, 106);
            else orbColor = COLOR_ACCENT;
            updateGradients();
            invalidate();
        }

        void setAudioLevel(float level) {
            audioLevel = Math.max(0f, Math.min(1f, level));
            invalidate();
        }

        @Override
        protected void onSizeChanged(int width, int height, int oldWidth, int oldHeight) {
            super.onSizeChanged(width, height, oldWidth, oldHeight);
            updateGradients();
        }

        private void updateGradients() {
            float radius = Math.min(getWidth(), getHeight()) * 0.34f;
            if (radius <= 0f) return;
            float cx = getWidth() / 2f;
            float cy = getHeight() / 2f;
            glowGradient = new RadialGradient(cx, cy, radius * 1.9f,
                    new int[]{withAlpha(orbColor, 110), withAlpha(orbColor, 34), Color.TRANSPARENT},
                    new float[]{0f, 0.56f, 1f}, Shader.TileMode.CLAMP);
            coreGradient = new RadialGradient(cx - radius * 0.24f, cy - radius * 0.30f, radius * 1.45f,
                    new int[]{Color.rgb(248, 255, 235), orbColor, Color.rgb(43, 52, 69)},
                    new float[]{0f, 0.48f, 1f}, Shader.TileMode.CLAMP);
            glowPaint.setShader(glowGradient);
            corePaint.setShader(coreGradient);
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            if (glowGradient == null || coreGradient == null) updateGradients();
            float density = getResources().getDisplayMetrics().density;
            float cx = getWidth() / 2f;
            float cy = getHeight() / 2f;
            float radius = Math.min(getWidth(), getHeight()) * 0.28f;
            float time = SystemClock.uptimeMillis() / 1000f;
            float pulse = (float) ((Math.sin(time * (state == DcodeBridge.VOICE_EVENT_THINK ? 5.6 : 2.2)) + 1d) / 2d);
            float scale = 1f + (state == DcodeBridge.VOICE_EVENT_LISTEN ? audioLevel * 0.12f : pulse * 0.055f);
            float alpha = state == DcodeBridge.VOICE_EVENT_MUTE ? 0.42f : 1f;

            canvas.save();
            canvas.translate(cx, cy);
            canvas.scale(scale, scale);
            canvas.translate(-cx, -cy);
            glowPaint.setAlpha((int) (255 * alpha));
            canvas.drawCircle(cx, cy, radius * 1.85f, glowPaint);
            corePaint.setAlpha((int) (255 * alpha));
            canvas.drawCircle(cx, cy, radius, corePaint);

            ringPaint.setStrokeWidth(1.5f * density);
            ringPaint.setColor(withAlpha(orbColor, (int) (150 * alpha)));
            canvas.save();
            canvas.rotate(time * 42f, cx, cy);
            canvas.drawArc(cx - radius * 1.24f, cy - radius * 1.24f,
                    cx + radius * 1.24f, cy + radius * 1.24f, 205f, 110f, false, ringPaint);
            canvas.restore();

            for (int i = 0; i < 4; i++) {
                double angle = time * (state == DcodeBridge.VOICE_EVENT_THINK ? 1.8 : 0.8) + i * Math.PI / 2d;
                float orbit = radius * (1.38f + 0.06f * (float) Math.sin(time * 1.9f + i));
                particlePaint.setColor(i % 2 == 0 ? withAlpha(orbColor, (int) (230 * alpha))
                        : withAlpha(Color.rgb(108, 196, 255), (int) (200 * alpha)));
                canvas.drawCircle(cx + (float) Math.cos(angle) * orbit,
                        cy + (float) Math.sin(angle) * orbit, (2f + (i % 2)) * density, particlePaint);
            }
            letterPaint.setColor(withAlpha(Color.WHITE, (int) (235 * alpha)));
            letterPaint.setTextSize(radius * 0.92f);
            Paint.FontMetrics metrics = letterPaint.getFontMetrics();
            canvas.drawText("D", cx, cy - (metrics.ascent + metrics.descent) / 2f, letterPaint);
            canvas.restore();
            if (isAttachedToWindow()) postInvalidateOnAnimation();
        }
    }

    private void animateUnscaledTransition(View view, long durationMs, float startAlpha,
            float startTranslationY, float startScale) {
        if (view == null) return;
        view.setAlpha(startAlpha);
        view.setTranslationY(startTranslationY);
        view.setScaleX(startScale);
        view.setScaleY(startScale);
        long startedAt = SystemClock.uptimeMillis();
        Runnable[] frame = new Runnable[1];
        frame[0] = () -> {
            if (!view.isAttachedToWindow()) {
                view.setAlpha(1f);
                view.setTranslationY(0f);
                view.setScaleX(1f);
                view.setScaleY(1f);
                return;
            }
            float progress = Math.min(1f, (SystemClock.uptimeMillis() - startedAt) / (float) durationMs);
            float spring = 1f - (float) (Math.exp(-4.5f * progress) * Math.cos(10f * progress));
            float eased = Math.max(0f, Math.min(1.08f, spring));
            float alphaProgress = Math.max(0f, Math.min(1f, eased));
            view.setAlpha(startAlpha + (1f - startAlpha) * alphaProgress);
            view.setTranslationY(startTranslationY * (1f - eased));
            view.setScaleX(startScale + (1f - startScale) * eased);
            view.setScaleY(startScale + (1f - startScale) * eased);
            if (progress < 1f) {
                view.postOnAnimation(frame[0]);
            } else {
                view.setAlpha(1f);
                view.setTranslationY(0f);
                view.setScaleX(1f);
                view.setScaleY(1f);
            }
        };
        view.postOnAnimation(frame[0]);
    }

    private void preparePopup(Dialog dialog) {
        Window window = dialog == null ? null : dialog.getWindow();
        if (window != null) window.setWindowAnimations(0);
    }

    private void animatePopupEntrance(Dialog dialog) {
        Window window = dialog == null ? null : dialog.getWindow();
        if (window != null) animateUnscaledTransition(window.getDecorView(), 360, 0f, dp(18), 0.96f);
    }

    private void showAnimatedDialog(Dialog dialog) {
        if (dialog == null) return;
        preparePopup(dialog);
        dialog.show();
        animatePopupEntrance(dialog);
    }

    private void showAnimatedDialog(AlertDialog.Builder builder) {
        showAnimatedDialog(builder.create());
    }

    private void scrollChatToBottom() {
        if (messages == null) return;
        messages.post(() -> {
            if (messages.getParent() instanceof ScrollView) {
                ((ScrollView) messages.getParent()).smoothScrollTo(0, messages.getHeight());
            }
        });
    }

    private void appendMessage(String speaker, String content, boolean user) {
        appendMessage(speaker, content, user, null);
    }

    private void appendMessage(String speaker, String content, boolean user, ArrayList<File> userImages) {
        ArrayList<File> attachedImages = user
                ? (userImages == null ? findImageAttachments(content) : new ArrayList<>(userImages))
                : new ArrayList<>();
        String displayContent = user ? stripImageMentions(content) : content;
        String copyContent = user ? displayContent : content;
        if (user && copyContent.isEmpty() && !attachedImages.isEmpty()) copyContent = "Shared an image";
        if (emptyState != null && emptyState.getParent() == messages) {
            messages.removeView(emptyState);
        }
        messages.setGravity(Gravity.TOP);
        LinearLayout message = new LinearLayout(this);
        message.setOrientation(LinearLayout.VERTICAL);
        TextView label = text(speaker, 10, user ? COLOR_ACCENT : COLOR_MUTED, true);
        label.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.addView(label, new LinearLayout.LayoutParams(0, dp(28), 1));
        TextView copy = text("Copy", 11, COLOR_MUTED, true);
        copy.setGravity(Gravity.CENTER);
        copy.setPadding(dp(10), dp(4), dp(4), dp(4));
        copy.setMinWidth(dp(UiTokens.TOUCH_TARGET));
        copy.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        copy.setContentDescription("Copy this message");
        String safeCopyContent = copyContent;
        copy.setOnClickListener(v -> copyTextToClipboard("message", safeCopyContent));
        header.addView(copy, new LinearLayout.LayoutParams(-2, dp(UiTokens.TOUCH_TARGET)));
        message.addView(header, new LinearLayout.LayoutParams(-1, -2));

        LinearLayout bubble = new LinearLayout(this);
        bubble.setOrientation(LinearLayout.VERTICAL);
        bubble.setPadding(dp(14), dp(12), dp(14), dp(12));
        bubble.setBackground(round(user ? COLOR_SURFACE_2 : COLOR_SURFACE, UiTokens.RADIUS_MD));
        if (displayContent.isEmpty() && !attachedImages.isEmpty()) displayContent = "Shared an image";
        if (!displayContent.isEmpty()) renderMarkdown(bubble, displayContent, user);
        for (File image : attachedImages) {
            addImageAttachmentPreview(bubble, image);
        }
        if (bubble.getChildCount() == 0) addMarkdownText(bubble, "…", 14, COLOR_TEXT, false);
        message.addView(bubble, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout.LayoutParams messageParams = new LinearLayout.LayoutParams(-1, -2);
        messageParams.bottomMargin = dp(10);
        messages.addView(message, messageParams);
        animateUnscaledTransition(message, 320, 0f, dp(12), 0.985f);
        scrollChatToBottom();
    }

    private void copyTextToClipboard(String label, String value) {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (clipboard == null) return;
        clipboard.setPrimaryClip(ClipData.newPlainText(label, value));
        toast("Copied to clipboard.");
    }

    private String stripImageMentions(String content) {
        return AttachmentPrompt.forDisplay(content);
    }

    private ArrayList<File> findImageAttachments(String content) {
        ArrayList<File> result = new ArrayList<>();
        File directory = new File(workspace, "attachments");
        String canonicalDirectory;
        try {
            canonicalDirectory = directory.getCanonicalPath();
        } catch (Exception ignored) {
            return result;
        }
        for (String token : content.split("\\s+")) {
            int marker = token.indexOf("@attachments/");
            if (marker < 0) continue;
            String tail = token.substring(marker + "@attachments/".length());
            int length = 0;
            while (length < tail.length()) {
                char c = tail.charAt(length);
                if (!(Character.isLetterOrDigit(c) || c == '_' || c == '-' || c == '.')) break;
                length++;
            }
            if (length == 0) continue;
            String name = tail.substring(0, length);
            String lower = name.toLowerCase(java.util.Locale.ROOT);
            if (!(lower.endsWith(".png") || lower.endsWith(".jpg") || lower.endsWith(".jpeg")
                    || lower.endsWith(".gif") || lower.endsWith(".webp"))) continue;
            try {
                File image = new File(directory, name).getCanonicalFile();
                if (image.isFile() && image.length() > 0 && image.length() <= MAX_IMAGE_ATTACHMENT_BYTES
                        && image.getParentFile() != null && canonicalDirectory.equals(image.getParentFile().getCanonicalPath())
                        && !result.contains(image)) {
                    result.add(image);
                }
            } catch (Exception ignored) {
            }
        }
        return result;
    }

    private void addImageAttachmentPreview(LinearLayout container, File file) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(0, dp(UiTokens.SPACE_4), 0, 0);
        card.setBackgroundColor(Color.TRANSPARENT);
        TextView caption = text("Image attachment", 12, COLOR_MUTED, false);
        caption.setMaxLines(1);
        caption.setEllipsize(android.text.TextUtils.TruncateAt.MIDDLE);
        caption.setPadding(dp(2), 0, dp(2), dp(6));
        card.addView(caption, new LinearLayout.LayoutParams(-1, -2));
        Bitmap bitmap = decodeAttachmentPreview(file);
        if (bitmap != null) {
            ImageView image = new ImageView(this);
            configureResponsiveImage(image, bitmap, dp(260));
            image.setContentDescription("Image attachment preview");
            image.setBackground(round(COLOR_BG, UiTokens.RADIUS_XL));
            image.setClipToOutline(true);
            card.addView(image, new LinearLayout.LayoutParams(-1, -2));
        } else {
            TextView unavailable = text("Preview unavailable on this device; the supported image file remains attached.", 12, COLOR_MUTED, false);
            card.addView(unavailable, new LinearLayout.LayoutParams(-1, -2));
        }
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(8);
        container.addView(card, params);
    }

    private void configureResponsiveImage(ImageView image, Bitmap bitmap, int maxHeightPx) {
        image.setImageBitmap(bitmap);
        image.setScaleType(ImageView.ScaleType.FIT_CENTER);
        image.setAdjustViewBounds(true);
        image.setMaxHeight(maxHeightPx);
        image.addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) -> {
            int width = right - left;
            int targetHeight = AttachmentPrompt.aspectHeightForWidth(
                    width, bitmap.getWidth(), bitmap.getHeight(), maxHeightPx);
            if (targetHeight <= 0 || bottom - top == targetHeight) return;
            ViewGroup.LayoutParams layout = image.getLayoutParams();
            if (layout != null && layout.height != targetHeight) {
                layout.height = targetHeight;
                image.setLayoutParams(layout);
            }
        });
    }

    private Bitmap decodeAttachmentPreview(File file) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getAbsolutePath(), bounds);
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = 1;
        while (Math.max(bounds.outWidth / options.inSampleSize, bounds.outHeight / options.inSampleSize) > 1400
                && options.inSampleSize < 32) {
            options.inSampleSize *= 2;
        }
        options.inPreferredConfig = Bitmap.Config.RGB_565;
        try {
            return BitmapFactory.decodeFile(file.getAbsolutePath(), options);
        } catch (OutOfMemoryError ignored) {
            return null;
        }
    }

    private void renderMarkdown(LinearLayout container, String markdown, boolean user) {
        String[] lines = markdown.split("\\n", -1);
        StringBuilder paragraph = new StringBuilder();
        StringBuilder code = new StringBuilder();
        boolean inCode = false;
        String language = "";
        for (String line : lines) {
            String trimmed = line.trim();
            if (trimmed.startsWith("```")) {
                if (inCode) {
                    addCodeBlock(container, code.toString(), language);
                    code.setLength(0);
                    language = "";
                    inCode = false;
                } else {
                    flushMarkdownParagraph(container, paragraph, user);
                    inCode = true;
                    language = trimmed.substring(3).trim();
                }
                continue;
            }
            if (inCode) {
                if (code.length() > 0) code.append('\n');
                code.append(line);
                continue;
            }
            if (trimmed.isEmpty()) {
                flushMarkdownParagraph(container, paragraph, user);
                continue;
            }
            if (trimmed.matches("[-*_]{3,}")) {
                flushMarkdownParagraph(container, paragraph, user);
                View divider = new View(this);
                divider.setBackgroundColor(Color.argb(68, 236, 239, 232));
                LinearLayout.LayoutParams dividerParams = new LinearLayout.LayoutParams(-1, dp(1));
                dividerParams.topMargin = dp(5);
                dividerParams.bottomMargin = dp(9);
                container.addView(divider, dividerParams);
                continue;
            }
            int headingLevel = 0;
            while (headingLevel < trimmed.length() && trimmed.charAt(headingLevel) == '#') headingLevel++;
            if (headingLevel > 0 && headingLevel <= 6 && headingLevel < trimmed.length() && trimmed.charAt(headingLevel) == ' ') {
                flushMarkdownParagraph(container, paragraph, user);
                addMarkdownTextWithImages(container, trimmed.substring(headingLevel + 1), headingLevel <= 2 ? 17 : 15, COLOR_TEXT, true);
                continue;
            }
            if (trimmed.startsWith(">")) {
                flushMarkdownParagraph(container, paragraph, user);
                addMarkdownTextWithImages(container, "┃ " + trimmed.substring(1).trim(), 13, COLOR_MUTED, false);
                continue;
            }
            if (trimmed.startsWith("- ") || trimmed.startsWith("* ") || trimmed.startsWith("+ ")) {
                flushMarkdownParagraph(container, paragraph, user);
                addMarkdownTextWithImages(container, "•  " + trimmed.substring(2), 14, COLOR_TEXT, false);
                continue;
            }
            if (trimmed.matches("^\\d+\\.\\s+.*")) {
                flushMarkdownParagraph(container, paragraph, user);
                addMarkdownTextWithImages(container, trimmed, 14, COLOR_TEXT, false);
                continue;
            }
            if (paragraph.length() > 0) paragraph.append('\n');
            paragraph.append(line);
        }
        if (inCode) addCodeBlock(container, code.toString(), language);
        flushMarkdownParagraph(container, paragraph, user);
    }

    private void flushMarkdownParagraph(LinearLayout container, StringBuilder paragraph, boolean user) {
        if (paragraph.length() == 0) return;
        addMarkdownTextWithImages(container, paragraph.toString(), 14, COLOR_TEXT, false);
        paragraph.setLength(0);
    }

    private void addMarkdownTextWithImages(LinearLayout container, String value, float size, int color, boolean bold) {
        Matcher images = Pattern.compile("!\\[([^\\]]*)\\]\\(([^\\s)]+)\\)").matcher(value);
        int cursor = 0;
        boolean foundImage = false;
        while (images.find()) {
            foundImage = true;
            if (images.start() > cursor) addMarkdownText(container, value.substring(cursor, images.start()), size, color, bold);
            String alt = images.group(1).trim();
            String source = images.group(2);
            if (source.startsWith("@attachments/")) {
                ArrayList<File> localImages = findImageAttachments(source);
                if (!localImages.isEmpty()) {
                    addImageAttachmentPreview(container, localImages.get(0));
                } else {
                    addMarkdownText(container, alt.isEmpty() ? "Image attachment unavailable." : alt, 14, COLOR_MUTED, false);
                }
            } else if (MarkdownImagePolicy.normalizeHttpsUrl(source) != null) {
                addRemoteMarkdownImage(container, source, alt);
            } else if (isSafeExternalUrl(source)) {
                String label = alt.isEmpty() ? "Open image" : alt;
                addMarkdownText(container, "Image: [" + label + "](" + source + ")", size, color, bold);
            } else {
                addMarkdownText(container, alt.isEmpty() ? "Unsupported image reference." : alt, size, COLOR_MUTED, bold);
            }
            cursor = images.end();
        }
        if (!foundImage) {
            addMarkdownText(container, value, size, color, bold);
        } else if (cursor < value.length()) {
            addMarkdownText(container, value.substring(cursor), size, color, bold);
        }
    }

    private void addRemoteMarkdownImage(LinearLayout container, String source, String alt) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(0, dp(UiTokens.SPACE_4), 0, 0);

        String description = alt.isEmpty() ? "remote image" : alt;
        Button load = new Button(this);
        load.setAllCaps(false);
        load.setText("Load image: " + description);
        load.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        load.setTextColor(COLOR_ACCENT);
        load.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        load.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        load.setPadding(dp(12), dp(8), dp(12), dp(8));
        load.setBackground(new RippleDrawable(
                ColorStateList.valueOf(withAlpha(COLOR_ACCENT, 42)),
                round(COLOR_SURFACE_2, UiTokens.RADIUS_MD), null));
        load.setContentDescription("Load remote image: " + description);

        ImageView image = new ImageView(this);
        image.setVisibility(View.GONE);
        image.setContentDescription(alt.isEmpty() ? "Remote image" : alt);
        image.setBackground(round(COLOR_BG, UiTokens.RADIUS_MD));
        image.setClipToOutline(true);

        TextView sourceLink = text("Open image source in browser", 12, COLOR_MUTED, false);
        sourceLink.setTextIsSelectable(false);
        sourceLink.setMinHeight(dp(32));
        sourceLink.setPadding(dp(2), dp(4), dp(2), 0);
        sourceLink.setOnClickListener(view -> new SafeMarkdownLinkSpan(source).onClick(view));
        sourceLink.setContentDescription("Open remote image source in browser");

        card.addView(load, new LinearLayout.LayoutParams(-1, -2));
        card.addView(image, new LinearLayout.LayoutParams(-1, -2));
        card.addView(sourceLink, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout.LayoutParams cardParams = new LinearLayout.LayoutParams(-1, -2);
        cardParams.bottomMargin = dp(8);
        container.addView(card, cardParams);

        load.setOnClickListener(view -> {
            load.setEnabled(false);
            load.setText("Loading image…");
            try {
                markdownImageWorker.execute(() -> {
                    Bitmap bitmap = downloadMarkdownImage(source);
                    runOnUiThread(() -> {
                        if (isFinishing() || isDestroyed()) return;
                        if (bitmap == null) {
                            load.setEnabled(true);
                            load.setText("Could not load image · tap to retry");
                            return;
                        }
                        configureResponsiveImage(image, bitmap, dp(320));
                        image.setVisibility(View.VISIBLE);
                        load.setVisibility(View.GONE);
                    });
                });
            } catch (RuntimeException rejected) {
                load.setEnabled(true);
                load.setText("Could not load image · tap to retry");
            }
        });
    }

    private Bitmap downloadMarkdownImage(String source) {
        String currentUrl = MarkdownImagePolicy.normalizeHttpsUrl(source);
        if (currentUrl == null) return null;
        for (int redirect = 0; redirect <= 3; redirect++) {
            HttpsURLConnection connection = null;
            try {
                URL url = new URL(currentUrl);
                String host = url.getHost();
                int port = url.getPort() >= 0 ? url.getPort() : url.getDefaultPort();
                InetAddress[] addresses = MarkdownImagePolicy.resolvePublicAddresses(host);
                if (addresses == null) return null;
                connection = (HttpsURLConnection) url.openConnection(Proxy.NO_PROXY);
                connection.setSSLSocketFactory(new PinnedHttpsSocketFactory(
                        host, port, addresses, 8_000, 10_000));
                connection.setConnectTimeout(8_000);
                connection.setReadTimeout(10_000);
                connection.setInstanceFollowRedirects(false);
                connection.setRequestProperty("Accept", "image/png,image/jpeg,image/webp,image/gif");
                int statusCode = connection.getResponseCode();
                if (statusCode >= 300 && statusCode < 400) {
                    String location = connection.getHeaderField("Location");
                    currentUrl = MarkdownImagePolicy.resolveHttpsRedirect(currentUrl, location);
                    if (currentUrl == null) return null;
                    continue;
                }
                if (statusCode != HttpsURLConnection.HTTP_OK
                        || !MarkdownImagePolicy.isSupportedContentType(connection.getContentType())) {
                    return null;
                }
                long contentLength = connection.getContentLengthLong();
                if (!MarkdownImagePolicy.isAllowedContentLength(contentLength)) return null;
                byte[] encoded;
                try (InputStream input = new BufferedInputStream(connection.getInputStream())) {
                    encoded = readMarkdownImageBytes(input);
                }
                if (encoded.length == 0) return null;
                BitmapFactory.Options bounds = new BitmapFactory.Options();
                bounds.inJustDecodeBounds = true;
                BitmapFactory.decodeByteArray(encoded, 0, encoded.length, bounds);
                if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
                BitmapFactory.Options options = new BitmapFactory.Options();
                options.inSampleSize = MarkdownImagePolicy.sampleSize(bounds.outWidth, bounds.outHeight);
                options.inPreferredConfig = Bitmap.Config.RGB_565;
                return BitmapFactory.decodeByteArray(encoded, 0, encoded.length, options);
            } catch (Exception | OutOfMemoryError ignored) {
                return null;
            } finally {
                if (connection != null) connection.disconnect();
            }
        }
        return null;
    }

    private byte[] readMarkdownImageBytes(InputStream input) throws IOException {
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        byte[] buffer = new byte[8_192];
        int read;
        while ((read = input.read(buffer)) != -1) {
            if (output.size() > MarkdownImagePolicy.MAX_IMAGE_BYTES - read) {
                throw new IOException("remote image exceeds byte limit");
            }
            output.write(buffer, 0, read);
        }
        return output.toByteArray();
    }

    private void addMarkdownText(LinearLayout container, String value, float size, int color, boolean bold) {
        TextView body = text("", size, color, bold);
        body.setText(formatInlineMarkdown(value));
        body.setTextIsSelectable(true);
        body.setMovementMethod(LinkMovementMethod.getInstance());
        body.setLinkTextColor(COLOR_ACCENT);
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.bottomMargin = dp(5);
        container.addView(body, params);
    }

    private SpannableStringBuilder formatInlineMarkdown(String value) {
        SpannableStringBuilder formatted = new SpannableStringBuilder(value);
        applySafeMarkdownLinks(formatted);
        applyDelimitedMarkup(formatted, Pattern.compile("`([^`]+)`"), 0);
        applyDelimitedMarkup(formatted, Pattern.compile("\\*\\*(.+?)\\*\\*"), 1);
        applyDelimitedMarkup(formatted, Pattern.compile("__(.+?)__"), 1);
        applyDelimitedMarkup(formatted, Pattern.compile("\\*([^*]+)\\*"), 2);
        applyDelimitedMarkup(formatted, Pattern.compile("_([^_]+)_"), 2);
        return formatted;
    }

    private void applySafeMarkdownLinks(SpannableStringBuilder formatted) {
        Pattern links = Pattern.compile("\\[([^\\]]+)\\]\\(([^\\s)]+)\\)");
        int cursor = 0;
        while (cursor < formatted.length()) {
            Matcher matcher = links.matcher(formatted);
            if (!matcher.find(cursor)) break;
            String label = matcher.group(1);
            String url = matcher.group(2);
            if (!isSafeExternalUrl(url)) {
                cursor = matcher.end();
                continue;
            }
            int start = matcher.start();
            formatted.replace(start, matcher.end(), label);
            int end = start + label.length();
            formatted.setSpan(new SafeMarkdownLinkSpan(url), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE);
            cursor = end;
        }
    }

    private void applyDelimitedMarkup(SpannableStringBuilder formatted, Pattern pattern, int style) {
        int cursor = 0;
        while (cursor < formatted.length()) {
            Matcher matcher = pattern.matcher(formatted);
            if (!matcher.find(cursor)) break;
            int start = matcher.start();
            String value = matcher.group(1);
            formatted.replace(start, matcher.end(), value);
            int end = start + value.length();
            if (end > start) {
                if (style == 0) {
                    formatted.setSpan(new TypefaceSpan("monospace"), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE);
                    formatted.setSpan(new BackgroundColorSpan(withAlpha(COLOR_ACCENT, 42)), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE);
                } else {
                    formatted.setSpan(new StyleSpan(style == 1 ? Typeface.BOLD : Typeface.ITALIC), start, end, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE);
                }
            }
            cursor = end;
        }
    }

    private void addCodeBlock(LinearLayout container, String source, String language) {
        String code = prettyPrintCode(source, language);
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(10), dp(8), dp(10), dp(8));
        GradientDrawable background = round(COLOR_BG, UiTokens.RADIUS_SM);
        background.setStroke(dp(1), withAlpha(COLOR_TEXT, 54));
        card.setBackground(background);
        LinearLayout heading = new LinearLayout(this);
        heading.setGravity(Gravity.CENTER_VERTICAL);
        TextView languageLabel = text(language.isEmpty() ? "CODE" : language.toUpperCase(java.util.Locale.ROOT), 10, COLOR_ACCENT, true);
        heading.addView(languageLabel, new LinearLayout.LayoutParams(0, dp(28), 1));
        TextView copy = text("Copy", 11, COLOR_TEXT, true);
        copy.setGravity(Gravity.CENTER);
        copy.setPadding(dp(8), dp(4), dp(4), dp(4));
        copy.setMinWidth(dp(UiTokens.TOUCH_TARGET));
        copy.setMinHeight(dp(UiTokens.TOUCH_TARGET));
        copy.setOnClickListener(v -> copyTextToClipboard("code", code));
        copy.setContentDescription("Copy code block");
        heading.addView(copy, new LinearLayout.LayoutParams(-2, dp(UiTokens.TOUCH_TARGET)));
        card.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        HorizontalScrollView horizontal = new HorizontalScrollView(this);
        horizontal.setHorizontalScrollBarEnabled(true);
        horizontal.setFillViewport(false);
        TextView snippet = text(code, 13, COLOR_TEXT, false);
        snippet.setTypeface(Typeface.MONOSPACE);
        snippet.setTextIsSelectable(true);
        snippet.setHorizontallyScrolling(true);
        snippet.setPadding(dp(2), dp(5), dp(8), dp(8));
        horizontal.addView(snippet, new FrameLayout.LayoutParams(-2, -2));
        card.addView(horizontal, new LinearLayout.LayoutParams(-1, -2));
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(4);
        params.bottomMargin = dp(8);
        container.addView(card, params);
    }

    private String prettyPrintCode(String code, String language) {
        if (!"json".equalsIgnoreCase(language)) return code;
        try {
            String trimmed = code.trim();
            if (trimmed.startsWith("[")) return new JSONArray(trimmed).toString(2);
            if (trimmed.startsWith("{")) return new JSONObject(trimmed).toString(2);
        } catch (Exception ignored) {
        }
        return code;
    }

    private boolean isSafeExternalUrl(String value) {
        try {
            Uri uri = Uri.parse(value);
            String scheme = uri.getScheme();
            return ("https".equalsIgnoreCase(scheme) || "http".equalsIgnoreCase(scheme))
                    && uri.getHost() != null && uri.getUserInfo() == null;
        } catch (Exception ignored) {
            return false;
        }
    }

    private final class SafeMarkdownLinkSpan extends ClickableSpan {
        private final String url;

        SafeMarkdownLinkSpan(String url) {
            this.url = url;
        }

        @Override public void updateDrawState(TextPaint paint) {
            super.updateDrawState(paint);
            paint.setColor(COLOR_ACCENT);
            paint.setUnderlineText(true);
        }

        @Override public void onClick(View widget) {
            if (!isSafeExternalUrl(url)) return;
            try {
                startActivity(Intent.createChooser(new Intent(Intent.ACTION_VIEW, Uri.parse(url)), "Open link"));
            } catch (Exception ignored) {
                toast("No app is available to open this link.");
            }
        }
    }


    private void toast(String message) { Toast.makeText(this, message, Toast.LENGTH_LONG).show(); }

    private void resetConversation() {
        conversationGeneration.invalidate();
        busy = false;
        speakNextResponse = false;
        removeThinkingIndicator();
        if (promptInput != null) promptInput.setEnabled(true);
        if (sendButton != null) setComposerProcessing(false);
        messages.removeAllViews();
        messages.setGravity(Gravity.BOTTOM);
        messages.addView(emptyState, new LinearLayout.LayoutParams(-1, -2));
    }

    private void showSidebar() {
        navigateToPage("more");
    }

    private void showSessions() {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before opening its saved sessions.");
            renderPage("project");
            return;
        }
        selectingSavedSessions = false;
        selectedSavedSessions.clear();
        navigateToPage("sessions");
        LinearLayout list = pageContent;
        loadSavedSessions(list);
    }

    private void loadSavedSessions(final LinearLayout list) {
        if (projectWorkspaceBlocked) {
            list.removeAllViews();
            addPageNote(list, "Reconnect the previously selected Project folder before opening saved sessions.");
            return;
        }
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
                try {
                    JSONArray rows = new JSONObject(json).optJSONArray("sessions");
                    renderSavedSessionRows(list, rows);
                } catch (Exception e) {
                    list.removeAllViews();
                    addPageButton(list, "Start a new session", () -> {
                        createSession();
                        resetConversation();
                        renderPage("chat");
                    });
                    addPageNote(list, "Could not parse the saved session list.");
                }
            });
        });
    }

    private void renderSavedSessionRows(final LinearLayout list, final JSONArray rows) {
        if (pageContent != list || !"sessions".equals(currentPage)) return;
        list.removeAllViews();
        addPageButton(list, "Start a new session", () -> {
            createSession();
            resetConversation();
            renderPage("chat");
        });
        addPageButton(list, selectingSavedSessions ? "Cancel selection" : "Select sessions", () -> {
            selectingSavedSessions = !selectingSavedSessions;
            if (!selectingSavedSessions) selectedSavedSessions.clear();
            renderSavedSessionRows(list, rows);
        });
        if (rows == null || rows.length() == 0) {
            selectedSavedSessions.clear();
            addPageNote(list, "No saved sessions found yet.");
            return;
        }

        if (selectingSavedSessions) {
            int validCount = 0;
            for (int i = 0; i < rows.length(); i++) {
                String id = rows.optJSONObject(i) == null ? "" : rows.optJSONObject(i).optString("id");
                if (isSafeSavedSessionId(id)) validCount++;
            }
            boolean allSelected = validCount > 0 && selectedSavedSessions.size() == validCount;
            addPageButton(list, allSelected ? "Clear selection" : "Select all", () -> {
                if (allSelected) {
                    selectedSavedSessions.clear();
                } else {
                    for (int i = 0; i < rows.length(); i++) {
                        JSONObject row = rows.optJSONObject(i);
                        String id = row == null ? "" : row.optString("id");
                        if (isSafeSavedSessionId(id)) selectedSavedSessions.add(id);
                    }
                }
                renderSavedSessionRows(list, rows);
            });
            addPageNote(list, selectedSavedSessions.size() + " selected. Rename works with one session; delete and export can use multiple.");
            TextView delete = addPageButton(list, "Delete selected", () -> confirmDeleteSavedSessions(list));
            delete.setEnabled(!selectedSavedSessions.isEmpty());
            delete.setAlpha(selectedSavedSessions.isEmpty() ? 0.48f : 1f);
            TextView rename = addPageButton(list, "Rename selected", () -> {
                if (selectedSavedSessions.size() == 1) {
                    renameSavedSession(list, selectedSavedSessions.iterator().next());
                }
            });
            rename.setEnabled(selectedSavedSessions.size() == 1);
            rename.setAlpha(selectedSavedSessions.size() == 1 ? 1f : 0.48f);
            TextView export = addPageButton(list, "Export selected to ZIP", this::chooseSavedSessionsExport);
            export.setEnabled(!selectedSavedSessions.isEmpty());
            export.setAlpha(selectedSavedSessions.isEmpty() ? 0.48f : 1f);
        }

        for (int i = 0; i < rows.length(); i++) {
            JSONObject row = rows.optJSONObject(i);
            if (row == null) continue;
            String id = row.optString("id");
            String prompt = row.optString("prompt");
            if (prompt.length() > 72) prompt = prompt.substring(0, 69) + "…";
            String label = row.optString("model", "model") + " · "
                    + (prompt.isEmpty() ? "Saved session" : prompt)
                    + " · " + row.optInt("message_count") + " messages";
            boolean selected = selectedSavedSessions.contains(id);
            String buttonLabel = selectingSavedSessions
                    ? (selected ? "[✓] " : "[ ] ") + label : label;
            TextView rowButton = addPageButton(list, buttonLabel, () -> {
                if (!selectingSavedSessions) {
                    resumeSession(id);
                    return;
                }
                if (!isSafeSavedSessionId(id)) {
                    toast("This saved session has an invalid name and cannot be managed.");
                    return;
                }
                if (!selectedSavedSessions.remove(id)) selectedSavedSessions.add(id);
                renderSavedSessionRows(list, rows);
            });
            if (selectingSavedSessions) {
                rowButton.setTextColor(selected ? COLOR_ACCENT : COLOR_TEXT);
                rowButton.setBackground(rippleRound(selected ? COLOR_ACCENT_CONTAINER : COLOR_SURFACE_2,
                        withAlpha(COLOR_TEXT, 24), UiTokens.RADIUS_SM));
                rowButton.setContentDescription((selected ? "Selected. " : "Not selected. ")
                        + label + ". Tap to toggle selection.");
            }
        }
    }

    private boolean isSafeSavedSessionId(String id) {
        return id != null && id.matches("[A-Za-z0-9_-]+");
    }

    private void confirmDeleteSavedSessions(LinearLayout list) {
        if (projectWorkspaceBlocked) { toast("Reconnect the Project folder before managing saved sessions."); renderPage("project"); return; }
        ArrayList<String> ids = new ArrayList<>(selectedSavedSessions);
        if (ids.isEmpty()) return;
        new AlertDialog.Builder(this)
                .setTitle("Delete saved sessions?")
                .setMessage("Delete " + ids.size() + " selected session" + (ids.size() == 1 ? "" : "s")
                        + " from this device? This cannot be undone.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Delete", (dialog, which) -> worker.execute(() -> {
                    int deleted = 0;
                    String firstError = "";
                    for (String id : ids) {
                        try {
                            String result = DcodeBridge.nativeDeleteSavedSession(workspace.getAbsolutePath(), id);
                            if (result != null && !result.startsWith("Dcode error:")) {
                                deleted++;
                            } else if (firstError.isEmpty()) {
                                firstError = result == null ? "Delete failed." : result;
                            }
                        } catch (Throwable error) {
                            if (firstError.isEmpty()) firstError = "Delete failed: " + error.getMessage();
                        }
                    }
                    final int deletedCount = deleted;
                    final String errorText = firstError;
                    runOnUiThread(() -> {
                        selectedSavedSessions.clear();
                        selectingSavedSessions = false;
                        loadSavedSessions(list);
                        toast(deletedCount + " session" + (deletedCount == 1 ? "" : "s") + " deleted"
                                + (errorText.isEmpty() ? "." : ". " + errorText));
                    });
                }))
                .show();
    }

    private void renameSavedSession(LinearLayout list, String oldId) {
        if (projectWorkspaceBlocked) { toast("Reconnect the Project folder before managing saved sessions."); renderPage("project"); return; }
        EditText name = new EditText(this);
        name.setSingleLine(true);
        name.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        name.setTextColor(COLOR_TEXT);
        name.setHintTextColor(COLOR_MUTED);
        name.setHint("Letters, numbers, - or _");
        name.setText(oldId);
        name.setSelection(name.length());
        name.setPadding(dp(14), dp(12), dp(14), dp(12));
        name.setBackground(round(COLOR_SURFACE_2, UiTokens.RADIUS_SM));
        new AlertDialog.Builder(this)
                .setTitle("Rename session")
                .setView(name)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Rename", (dialog, which) -> {
                    String newId = name.getText().toString().trim();
                    if (!isSafeSavedSessionId(newId)) {
                        toast("Use only letters, numbers, - and _ in a session name.");
                        return;
                    }
                    worker.execute(() -> {
                        final String result;
                        try {
                            result = DcodeBridge.nativeRenameSavedSession(sessionId,
                                    workspace.getAbsolutePath(), oldId, newId);
                        } catch (Throwable error) {
                            runOnUiThread(() -> toast("Rename failed: " + error.getMessage()));
                            return;
                        }
                        runOnUiThread(() -> {
                            selectedSavedSessions.clear();
                            selectingSavedSessions = false;
                            loadSavedSessions(list);
                            if (result != null && !result.startsWith("Dcode error:")) toast("Session renamed.");
                            else toast(result == null ? "Rename failed." : result);
                        });
                    });
                })
                .show();
    }

    private void chooseSavedSessionsExport() {
        if (projectWorkspaceBlocked) { toast("Reconnect the Project folder before exporting saved sessions."); renderPage("project"); return; }
        if (selectedSavedSessions.isEmpty()) return;
        pendingSessionExportIds = new ArrayList<>(selectedSavedSessions);
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("application/zip");
        intent.putExtra(Intent.EXTRA_TITLE, "dcode-sessions.zip");
        startActivityForResult(intent, REQUEST_SESSION_EXPORT);
    }

    private void exportSavedSessions(Uri uri) {
        ArrayList<String> ids = new ArrayList<>(pendingSessionExportIds);
        pendingSessionExportIds.clear();
        if (projectWorkspaceBlocked) { toast("Reconnect the Project folder before exporting saved sessions."); renderPage("project"); return; }
        worker.execute(() -> {
            try {
                File root = workspace.getCanonicalFile();
                File directory = new File(root, ".dcode/sessions").getCanonicalFile();
                String rootPrefix = root.getPath() + File.separator;
                if (!directory.getPath().startsWith(rootPrefix) || !directory.isDirectory()) {
                    throw new IllegalStateException("The private session folder is unavailable.");
                }
                OutputStream destination = getContentResolver().openOutputStream(uri);
                if (destination == null) throw new IllegalStateException("Could not open the selected ZIP destination.");
                try (ZipOutputStream zip = new ZipOutputStream(new BufferedOutputStream(destination))) {
                    byte[] buffer = new byte[16 * 1024];
                    for (String id : ids) {
                        if (!isSafeSavedSessionId(id)) throw new IllegalArgumentException("Invalid saved session name.");
                        File source = new File(directory, id + ".json");
                        String canonical = source.getCanonicalPath();
                        if (!canonical.equals(source.getAbsolutePath()) || !source.isFile()) {
                            throw new IllegalStateException("A selected session file is missing or unsafe.");
                        }
                        zip.putNextEntry(new ZipEntry(".dcode/sessions/" + id + ".json"));
                        try (InputStream input = new BufferedInputStream(new FileInputStream(source))) {
                            int read;
                            while ((read = input.read(buffer)) != -1) zip.write(buffer, 0, read);
                        }
                        zip.closeEntry();
                    }
                    zip.finish();
                }
                runOnUiThread(() -> toast("Selected sessions exported to ZIP."));
            } catch (Exception error) {
                runOnUiThread(() -> toast("Session ZIP export failed: " + error.getMessage()));
            }
        });
    }

    private void resumeSession(String savedId) {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before resuming a session.");
            renderPage("project");
            return;
        }
        if (savedId == null || savedId.isEmpty()) { toast("Session ID is missing."); return; }
        long activeSessionId = sessionId;
        if (activeSessionId == 0) { toast("Start a session before resuming a saved session."); return; }
        long resumeGeneration = ++sessionGeneration;
        worker.execute(() -> {
            final String result;
            try {
                result = DcodeBridge.nativeResumeSession(activeSessionId, savedId);
            } catch (Throwable error) {
                runOnUiThread(() -> toast("Resume failed: " + error.getMessage()));
                return;
            }
            if (!TranscriptSessionPolicy.resumeSucceeded(result)) {
                String detail = result == null ? "Dcode returned no response." : result;
                runOnUiThread(() -> toast("Resume failed: " + detail));
                return;
            }
            runOnUiThread(() -> {
                if (!TranscriptSessionPolicy.resumeCallbackIsCurrent(
                        activeSessionId, resumeGeneration, sessionId, sessionGeneration)) {
                    return;
                }
                resetConversation();
                setStatusMessage("");
                renderPage("chat");
                appendMessage("DCODE", "Resumed saved session " + savedId
                        + (result.isEmpty() ? "" : "\n" + result), false);
                toast("Session resumed. You can continue in the composer.");
            });
        });
    }

    private void showServer() {
        navigateToPage("server");
    }

    private void runServerAction(int action, String password, int port) {
        if (action == 0 && projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before starting the server.");
            renderPage("project");
            return;
        }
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
            showAnimatedDialog(new AlertDialog.Builder(this)
                    .setTitle("Enable accessibility actions?")
                    .setMessage("Dcode's accessibility service is currently disabled. Enable it only if you choose to; Android will show the system settings page. Dcode does not read events in the background.")
                    .setNegativeButton("Not now", null)
                    .setPositiveButton("Open accessibility settings",
                            (dialog, which) -> startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))));
            return;
        }
        String[] actions = {"Read visible text", "Tap exact visible text", "Type into focused field", "Back", "Open a launcher app…"};
        showAnimatedDialog(new AlertDialog.Builder(this)
                .setTitle("Approve one action")
                .setMessage("No background reading. Each action needs separate approval.")
                .setItems(actions, (dialog, which) -> {
                    if (which == 4) {
                        showLauncherApps();
                        return;
                    }
                    EditText input = new EditText(this);
                    if (which == 1) input.setHint("Exact visible text");
                    if (which == 2) input.setHint("Text to type");
                    Runnable action = () -> {
                        DcodeAccessibilityService current = DcodeAccessibilityService.getInstance();
                        if (current == null) {
                            toast("Service is disabled. Enable it in Accessibility settings.");
                            return;
                        }
                        if (which == 0) {
                            String visible = current.readVisibleText();
                            showAnimatedDialog(new AlertDialog.Builder(this)
                                    .setTitle("Visible text")
                                    .setMessage(visible.isEmpty() ? "No readable visible text." : visible)
                                    .setPositiveButton("OK", null));
                        } else {
                            boolean ok = which == 1 ? current.clickExactText(input.getText().toString())
                                    : which == 2 ? current.typeIntoFocusedField(input.getText().toString())
                                    : current.goBack();
                            toast(ok ? "Action completed." : "Action was not possible.");
                        }
                    };
                    if (which == 0 || which == 3) {
                        showAnimatedDialog(new AlertDialog.Builder(this)
                                .setTitle("Approve this action once?")
                                .setPositiveButton("Approve once", (confirm, choice) -> action.run())
                                .setNegativeButton("Cancel", null));
                    } else {
                        showAnimatedDialog(new AlertDialog.Builder(this)
                                .setTitle("Review action")
                                .setView(input)
                                .setPositiveButton("Review & approve", (review, choice) ->
                                        showAnimatedDialog(new AlertDialog.Builder(this)
                                                .setMessage("Approve this one-time action?")
                                                .setPositiveButton("Approve once", (confirm, approve) -> action.run())
                                                .setNegativeButton("Cancel", null)))
                                .setNegativeButton("Cancel", null));
                    }
                })
                .setNeutralButton("Manage in Android settings",
                        (dialog, which) -> startActivity(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)))
                .setNegativeButton("Close", null));
    }

    private void showLauncherApps() {
        java.util.List<android.content.pm.ResolveInfo> apps = getPackageManager().queryIntentActivities(
                new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0);
        java.util.ArrayList<android.content.pm.ResolveInfo> usable = new java.util.ArrayList<>();
        for (android.content.pm.ResolveInfo app : apps) {
            if (app.activityInfo != null && !getPackageName().equals(app.activityInfo.packageName)) usable.add(app);
        }
        if (usable.isEmpty()) {
            toast("No launchable apps found.");
            return;
        }
        String[] names = new String[usable.size()];
        for (int i = 0; i < names.length; i++) names[i] = usable.get(i).loadLabel(getPackageManager()).toString();
        showAnimatedDialog(new AlertDialog.Builder(this)
                .setTitle("Choose app to open")
                .setItems(names, (dialog, which) -> {
                    android.content.pm.ResolveInfo selected = usable.get(which);
                    showAnimatedDialog(new AlertDialog.Builder(this)
                            .setMessage("Open " + names[which] + " now?")
                            .setPositiveButton("Open", (confirm, choice) -> {
                                Intent launch = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
                                        .setClassName(selected.activityInfo.packageName, selected.activityInfo.name);
                                startActivity(launch);
                            })
                            .setNegativeButton("Cancel", null));
                })
                .setNegativeButton("Cancel", null));
    }

    private void checkUpdate() {
        if (updateOperationActive) return;
        updateOperationActive = true;
        long checkToken = ++updateCheckGeneration;
        showUpdateCheckLoading();
        updateCheckTimeout = () -> {
            if (!updateOperationActive || checkToken != updateCheckGeneration) return;
            updateCheckTimeout = null;
            updateCheckGeneration++;
            dismissUpdateProgress();
            updateOperationActive = false;
            showUpdateCheckError("The check took too long. Check your connection and try again.");
        };
        updateProgressHandler.postDelayed(updateCheckTimeout, 40_000);
        updaterWorker.execute(() -> {
            try {
                PackageInfo info = getPackageManager().getPackageInfo(getPackageName(), 0);
                int installedCode = Build.VERSION.SDK_INT >= 28 ? (int) info.getLongVersionCode() : info.versionCode;
                JSONObject data = new JSONObject(DcodeBridge.nativeCheckUpdate(installedCode, Build.VERSION.SDK_INT));
                runOnUiThread(() -> {
                    if (checkToken != updateCheckGeneration) return;
                    clearUpdateCheckTimeout();
                    dismissUpdateProgress();
                    updateOperationActive = false;
                    String state = data.optString("status", "error");
                    if ("update_available".equals(state)) {
                        JSONObject manifest = data.optJSONObject("manifest");
                        if (manifest == null) {
                            showUpdateCheckError("The release manifest did not include update details. Retry the check.");
                            return;
                        }
                        String version = manifest.optString("version_name", "new beta");
                        long sizeBytes = manifest.optLong("size_bytes", -1);
                        String sizeLabel = sizeBytes > 0
                                ? String.format(java.util.Locale.US, "%.2f MiB", sizeBytes / (1024.0 * 1024.0))
                                : "size unavailable";
                        String detail = "Version " + version + " is available (" + sizeLabel + ").\n\n"
                                + "Download and verify the APK? Android will ask before installation.";
                        String manifestJson = manifest.toString();
                        showAnimatedDialog(new AlertDialog.Builder(this).setTitle("Update available")
                                .setMessage(detail)
                                .setNegativeButton("Not now", null)
                                .setPositiveButton("Download", (dialog, which) -> downloadUpdate(manifestJson)));
                    } else if ("up_to_date".equals(state)) {
                        showAnimatedDialog(new AlertDialog.Builder(this)
                                .setTitle("Dcode is up to date")
                                .setMessage("You have version " + info.versionName
                                        + ". No newer compatible beta is available.")
                                .setPositiveButton("OK", null));
                    } else if ("incompatible".equals(state)) {
                        showAnimatedDialog(new AlertDialog.Builder(this)
                                .setTitle("No compatible update")
                                .setMessage("A newer beta is available, but it requires a newer Android version.")
                                .setPositiveButton("OK", null));
                    } else {
                        showUpdateCheckError(data.optString("error", "Could not verify the release manifest."));
                    }
                });
            } catch (Throwable error) {
                runOnUiThread(() -> {
                    if (checkToken != updateCheckGeneration) return;
                    clearUpdateCheckTimeout();
                    dismissUpdateProgress();
                    updateOperationActive = false;
                    showUpdateCheckError(error.getMessage() == null
                            ? "Could not complete the update check. Check your connection and retry."
                            : error.getMessage());
                });
            }
        });
    }

    private void showUpdateCheckLoading() {
        dismissUpdateProgress();
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(8), dp(10), dp(8), dp(10));
        ProgressBar spinner = new ProgressBar(this);
        spinner.setIndeterminate(true);
        row.addView(spinner, new LinearLayout.LayoutParams(dp(28), dp(28)));
        TextView message = text("Contacting the release manifest…\nThis usually finishes within 30 seconds.",
                14, COLOR_TEXT, false);
        message.setPadding(dp(14), 0, 0, 0);
        row.addView(message, new LinearLayout.LayoutParams(0, -2, 1));
        updateProgressDialog = new AlertDialog.Builder(this)
                .setTitle("Checking for updates")
                .setView(row)
                .create();
        updateProgressDialog.setCancelable(false);
        updateProgressDialog.setCanceledOnTouchOutside(false);
        updateProgressDialog.setOnDismissListener(dialog -> updateProgressDialog = null);
        updateProgressDialog.show();
    }

    private void clearUpdateCheckTimeout() {
        if (updateCheckTimeout != null) updateProgressHandler.removeCallbacks(updateCheckTimeout);
        updateCheckTimeout = null;
    }

    private void showUpdateCheckError(String detail) {
        String message = "Couldn't verify the latest beta. Check your connection and try again.";
        if (detail != null && !detail.trim().isEmpty()) message += "\n\nDetails: " + detail.trim();
        showAnimatedDialog(new AlertDialog.Builder(this)
                .setTitle("Update check failed")
                .setMessage(message)
                .setNegativeButton("Close", null)
                .setPositiveButton("Retry", (dialog, which) -> checkUpdate()));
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
                UpdateApkCache.pruneUpdateApks(getCacheDir(), path);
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
    static void clearCompletedUpdatePreferences(Context context, String installedPath) {
        if (context == null || installedPath == null || installedPath.isEmpty()) return;
        android.content.SharedPreferences preferences = context.getSharedPreferences(
                MainActivity.class.getSimpleName(), Context.MODE_PRIVATE);
        if (installedPath.equals(preferences.getString(UPDATE_PATH, ""))) {
            preferences.edit().remove(UPDATE_PATH).remove(UPDATE_MANIFEST).apply();
        }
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
        updateProgressDots = new AnimatedDotsView(this);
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
            updateProgressDialog = null;
            updateProgressBar = null;
            updateProgressSubtitle = null;
            updateProgressDots = null;
        });
        showAnimatedDialog(updateProgressDialog);
        if (updateProgressDialog.getWindow() != null) {
            updateProgressDialog.getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
        }
    }

    private void startUpdateProgressPolling(JSONObject manifest) {
        if (updateProgressPoller != null) updateProgressHandler.removeCallbacks(updateProgressPoller);
        final long expectedBytes = manifest.optLong("size_bytes", -1);
        final int versionCode = manifest.optInt("version_code", -1);
        final int processId = android.os.Process.myPid();
        final long downloadStartedAtMillis = System.currentTimeMillis();
        updateProgressPoller = new Runnable() {
            @Override public void run() {
                if (updateProgressDialog == null || updateProgressBar == null || updateProgressSubtitle == null) return;
                File partial = UpdateProgressFile.findCurrentPartial(
                        getCacheDir(), versionCode, processId, downloadStartedAtMillis);
                long downloaded = partial == null ? 0 : partial.length();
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
        PackageInstaller installer = getPackageManager().getPackageInstaller();
        int sessionId = -1;
        try {
            File apk = new File(path);
            if (!apk.isFile()) throw new Exception("Downloaded APK is missing.");
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                    PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName("com.dikaofcx.dcode");
            sessionId = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(sessionId)) {
                try (InputStream input = new FileInputStream(apk);
                     OutputStream output = session.openWrite("base.apk", 0, apk.length())) {
                    byte[] buffer = new byte[65536];
                    int count;
                    while ((count = input.read(buffer)) != -1) output.write(buffer, 0, count);
                    session.fsync(output);
                }
                Intent callback = new Intent(this, UpdateInstallReceiver.class)
                        .setAction(UpdateInstallReceiver.ACTION_INSTALL_STATUS)
                        .putExtra(UpdateInstallReceiver.EXTRA_APK_PATH, apk.getAbsolutePath());
                PendingIntent pendingIntent = PendingIntent.getBroadcast(this, sessionId, callback,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
                session.commit(pendingIntent.getIntentSender());
            }
            runOnUiThread(() -> {
                dismissUpdateProgress();
                updateOperationActive = false;
            });
        } catch (Throwable error) {
            if (sessionId >= 0) {
                try {
                    installer.abandonSession(sessionId);
                } catch (Throwable ignored) {
                }
            }
            String detail = error.getMessage() == null ? error.getClass().getSimpleName() : error.getMessage();
            runOnUiThread(() -> {
                dismissUpdateProgress();
                updateOperationActive = false;
                toast("Install preparation failed: " + detail);
            });
        }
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
        android.content.SharedPreferences preferences = getPreferences(MODE_PRIVATE);
        boolean committed = preferences.edit()
                .putString("model", nextModel)
                .putString("base_url", nextBase)
                .putString("protocol", nextProtocol)
                .putString("vision_model", nextVisionModel)
                .commit();
        if (!committed
                || !nextModel.equals(preferences.getString("model", ""))
                || !nextBase.equals(preferences.getString("base_url", ""))
                || !nextProtocol.equals(preferences.getString("protocol", ""))
                || !nextVisionModel.equals(preferences.getString("vision_model", ""))) {
            toast("Could not confirm provider settings were saved. Please try again.");
            return;
        }
        createSession();
        if (sessionId == 0) {
            toast("Settings saved for " + nextModel + ", but Dcode could not start the agent. Check the model and endpoint.");
        } else {
            toast("Provider settings saved for " + nextModel + ".");
        }
    }

    private void exportProjectProviderSettings(EditText model, EditText baseUrl, EditText protocol,
                                               EditText visionModel) {
        if (projectTree == null || projectWorkspaceBlocked) {
            toast("Connect a supported local Project folder before sharing settings.");
            return;
        }
        try {
            JSONObject result = new JSONObject(DcodeBridge.nativeSaveProjectProviderSettings(
                    workspace.getAbsolutePath(), model.getText().toString().trim(),
                    baseUrl.getText().toString().trim(), protocol.getText().toString().trim(),
                    visionModel.getText().toString().trim()));
            if (!result.optBoolean("ok")) {
                toast("Could not export settings: " + result.optString("error", "invalid settings"));
                return;
            }
            toast("Non-secret settings exported to .dcode/provider.json.");
        } catch (Exception error) {
            toast("Could not export Project settings: " + error.getMessage());
        }
    }

    private void importProjectProviderSettings(EditText model, EditText baseUrl, EditText protocol,
                                               EditText visionModel, CheckBox clearKey) {
        if (projectTree == null || projectWorkspaceBlocked) {
            toast("Connect a supported local Project folder before importing settings.");
            return;
        }
        try {
            JSONObject result = new JSONObject(DcodeBridge.nativeLoadProjectProviderSettings(
                    workspace.getAbsolutePath()));
            if (!result.optBoolean("ok")) {
                toast("Could not import settings: " + result.optString("error", "invalid settings"));
                return;
            }
            JSONObject shared = result.optJSONObject("settings");
            if (shared == null) {
                toast("This Project has no shared provider settings to import.");
                return;
            }
            String sharedProtocol = shared.optString("protocol", "").toLowerCase(java.util.Locale.ROOT);
            if (!sharedProtocol.equals("openai") && !sharedProtocol.equals("anthropic")
                    && !sharedProtocol.equals("google")) {
                toast("This protocol is not supported by the Android app; settings were not changed.");
                return;
            }
            model.setText(shared.optString("model", ""));
            baseUrl.setText(shared.optString("base_url", ""));
            protocol.setText(sharedProtocol);
            visionModel.setText(shared.isNull("vision_model") ? "" : shared.optString("vision_model", ""));
            clearKey.setChecked(false);
            toast("Shared settings loaded for review. Tap Save settings to apply; your saved API key stays local.");
        } catch (Exception error) {
            toast("Could not import Project settings: " + error.getMessage());
        }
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

    private boolean projectStoragePermissionMissing() {
        if (Build.VERSION.SDK_INT >= 30) return !android.os.Environment.isExternalStorageManager();
        return checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED
                || checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED;
    }

    private boolean hasActiveLocalProject() {
        return !projectWorkspaceBlocked && projectTree != null && workspace != null && workspace.isDirectory();
    }

    private static boolean shouldBlockLocalProject(boolean hasSavedTree, boolean hasInMemoryTree) {
        return hasSavedTree || hasInMemoryTree;
    }

    private boolean hasConfiguredLocalProject() {
        String savedTree = getPreferences(MODE_PRIVATE).getString(PREF_PROJECT_TREE_URI, "");
        return shouldBlockLocalProject(savedTree != null && !savedTree.isEmpty(), projectTree != null);
    }

    private void openAllFilesAccessSettings() {
        if (Build.VERSION.SDK_INT < 30) {
            chooseProjectTree();
            return;
        }
        Intent appSettings = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                Uri.parse("package:" + getPackageName()));
        try {
            startActivityForResult(appSettings, REQUEST_STORAGE_ACCESS);
        } catch (Exception appSettingsError) {
            try {
                startActivityForResult(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION), REQUEST_STORAGE_ACCESS);
            } catch (Exception settingsError) {
                toast("Open Android Settings and grant Dcode All files access, then return and reconnect a local Project folder.");
            }
        }
    }

    private void chooseProjectTree() {
        if (busy || projectOperation) {
            Toast.makeText(this, "Wait for the current task to finish first.", Toast.LENGTH_SHORT).show();
            return;
        }
        if (projectStoragePermissionMissing()) {
            if (shouldBlockLocalProject(hasConfiguredLocalProject(), projectWorkspaceBlocked)) {
                blockUnavailableProject(getPreferences(MODE_PRIVATE), Build.VERSION.SDK_INT >= 30
                        ? "All files access is required before connecting a local Project folder. Grant it, then choose the folder again."
                        : "Read and write storage access is required before connecting a local Project folder. Grant it, then choose the folder again.");
                renderPage("project");
            }
            if (Build.VERSION.SDK_INT >= 30) openAllFilesAccessSettings();
            else requestPermissions(new String[]{Manifest.permission.READ_EXTERNAL_STORAGE,
                    Manifest.permission.WRITE_EXTERNAL_STORAGE}, REQUEST_LEGACY_STORAGE);
            return;
        }
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        startActivityForResult(intent, REQUEST_TREE);
    }

    private void activatePendingProjectTree() {
        if (pendingProjectTree == null) return;
        if (!beginProjectOperation("CONNECTING PROJECT FOLDER…")) return;
        final Uri selected = pendingProjectTree;
        final int selectedFlags = pendingProjectTreeFlags;
        final String savedTreeUri = getPreferences(MODE_PRIVATE).getString(PREF_PROJECT_TREE_URI, "");
        final boolean hadActiveLocalProject = hasActiveLocalProject();
        final Uri previousTree = projectTree != null ? projectTree
                : (savedTreeUri == null || savedTreeUri.isEmpty() ? null : Uri.parse(savedTreeUri));
        worker.execute(() -> {
            boolean hadPermission = workspaceManager.hasReadWriteTreePermission(selected);
            File selectedRoot;
            try {
                workspaceManager.persistTreePermission(selected, selectedFlags);
                selectedRoot = LocalProjectPathResolver.resolveWithAccessCheck(this, selected);
                if (selectedRoot == null) throw new java.io.IOException("Choose a folder from local Android shared storage, not a cloud provider.");
                if (!selectedRoot.isDirectory()) throw new java.io.IOException("The selected project folder is not available as a local directory.");
            } catch (Exception error) {
                if (!hadPermission) workspaceManager.releaseTreePermission(selected);
                final String message = error.getMessage() == null ? "Folder access failed." : error.getMessage();
                runOnUiThread(() -> {
                    if (!hadActiveLocalProject) {
                        blockUnavailableProject(getPreferences(MODE_PRIVATE),
                                "The selected folder could not be connected directly: " + message
                                        + " Choose a supported local folder after granting the required access. Dcode will not use its app-private workspace as a substitute.");
                        renderPage("project");
                    }
                    finishProjectOperation("Could not connect the selected folder: " + message);
                });
                return;
            }
            String nextName = "Folder · " + folderDisplayName(selected);
            getPreferences(MODE_PRIVATE).edit()
                    .putString(PREF_PROJECT_TREE_URI, selected.toString())
                    .putString(PREF_PROJECT_TREE_NAME, nextName)
                    .putBoolean(PREF_PROJECT_LOCAL_REQUIRED, false)
                    .apply();
            if (previousTree != null && !previousTree.equals(selected)) workspaceManager.releaseTreePermission(previousTree);
            runOnUiThread(() -> {
                if (isFinishing()) return;
                workspace = selectedRoot;
                projectTree = selected;
                projectWorkspaceBlocked = false;
                pendingProjectTree = null;
                pendingProjectTreeFlags = 0;
                pendingProjectZip = null;
                projectRestoreMessage = "";
                projectName = nextName;
                updateProjectHeaderLabel();
                resetConversation();
                createSession();
                renderPage("project");
                finishProjectOperation("Connected " + folderDisplayName(selected) + ". The agent, shell, Git, and built-in editor now use this folder directly.");
            });
        });
    }
    private void showFolderImportProgressDialog(AtomicBoolean cancelRequested) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(22), dp(20), dp(22), dp(18));
        card.setBackground(round(COLOR_SURFACE, 22));
        TextView title = text("Importing folder", 19, COLOR_TEXT, true);
        card.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView explanation = text("Large files are copied one at a time. Available device storage is checked as the import runs; the current project stays active until it finishes.", 13, COLOR_MUTED, false);
        LinearLayout.LayoutParams explanationParams = new LinearLayout.LayoutParams(-1, -2);
        explanationParams.topMargin = dp(8);
        card.addView(explanation, explanationParams);
        folderImportProgressText = text("Preparing selected folder…", 12, COLOR_TEXT, false);
        folderImportProgressText.setMaxLines(3);
        folderImportProgressText.setEllipsize(android.text.TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams progressTextParams = new LinearLayout.LayoutParams(-1, -2);
        progressTextParams.topMargin = dp(14);
        card.addView(folderImportProgressText, progressTextParams);
        folderImportProgressBar = new ProgressBar(this);
        folderImportProgressBar.setIndeterminate(true);
        folderImportProgressBar.setIndeterminateTintList(android.content.res.ColorStateList.valueOf(COLOR_ACCENT));
        LinearLayout.LayoutParams barParams = new LinearLayout.LayoutParams(-1, dp(5));
        barParams.topMargin = dp(12);
        card.addView(folderImportProgressBar, barParams);
        folderImportCancelButton = actionButton("Cancel import", COLOR_SURFACE_2, COLOR_TEXT);
        folderImportCancelButton.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams cancelParams = new LinearLayout.LayoutParams(-1, dp(48));
        cancelParams.topMargin = dp(16);
        card.addView(folderImportCancelButton, cancelParams);
        folderImportCancelButton.setOnClickListener(v -> {
            cancelRequested.set(true);
            folderImportCancelButton.setEnabled(false);
            folderImportCancelButton.setText("Cancelling…");
            if (folderImportProgressText != null) folderImportProgressText.setText("Cancelling after the current copy chunk…");
        });
        folderImportProgressDialog = new AlertDialog.Builder(this).setView(card).create();
        folderImportProgressDialog.setCancelable(false);
        folderImportProgressDialog.setCanceledOnTouchOutside(false);
        showAnimatedDialog(folderImportProgressDialog);
        if (folderImportProgressDialog.getWindow() != null) {
            folderImportProgressDialog.getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
        }
    }
    private void updateFolderImportProgress(int entries, long bytes, String relativePath) {
        if (folderImportProgressDialog == null || !folderImportProgressDialog.isShowing() || folderImportProgressText == null) return;
        String path = relativePath == null || relativePath.isEmpty() ? "Preparing selected folder…" : relativePath;
        folderImportProgressText.setText("Copied " + formatByteCount(bytes) + " · " + entries + " entries\n" + path);
    }
    private void dismissFolderImportProgressDialog() {
        if (folderImportProgressDialog != null && folderImportProgressDialog.isShowing()) folderImportProgressDialog.dismiss();
        folderImportProgressDialog = null;
        folderImportProgressText = null;
        folderImportCancelButton = null;
        folderImportProgressBar = null;
    }
    private String formatByteCount(long bytes) {
        if (bytes < 1024L) return bytes + " B";
        String[] units = {"KiB", "MiB", "GiB", "TiB"};
        double value = bytes;
        int unit = -1;
        do { value /= 1024.0; unit++; } while (value >= 1024.0 && unit < units.length - 1);
        return String.format(java.util.Locale.ROOT, "%.1f %s", value, units[unit]);
    }

    private void showAttachmentOptions() {
        if (busy || projectOperation) {
            toast("Wait for the current task to finish first.");
            return;
        }
        if (attachmentSheet != null && attachmentSheet.isShowing()) return;

        Dialog dialog = new Dialog(this);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        LinearLayout sheet = new LinearLayout(this);
        sheet.setOrientation(LinearLayout.VERTICAL);
        int surface = darkPalette ? COLOR_SURFACE : Color.WHITE;
        GradientDrawable sheetBackground = round(surface, UiTokens.RADIUS_XL);
        sheetBackground.setStroke(dp(1), withAlpha(COLOR_TEXT, darkPalette ? 30 : 38));
        sheet.setBackground(sheetBackground);
        sheet.setPadding(dp(20), dp(10), dp(20), dp(24));

        View handle = new View(this);
        handle.setBackground(round(withAlpha(COLOR_MUTED, darkPalette ? 150 : 110), UiTokens.RADIUS_CAPSULE));
        LinearLayout.LayoutParams handleParams = new LinearLayout.LayoutParams(dp(38), dp(4));
        handleParams.gravity = Gravity.CENTER_HORIZONTAL;
        handleParams.bottomMargin = dp(16);
        sheet.addView(handle, handleParams);

        TextView title = text("Add to prompt", 20, COLOR_TEXT, true);
        title.setGravity(Gravity.CENTER_VERTICAL);
        sheet.addView(title, new LinearLayout.LayoutParams(-1, -2));
        TextView note = text("Choose something Dcode can attach here.", 13, COLOR_MUTED, false);
        LinearLayout.LayoutParams noteParams = new LinearLayout.LayoutParams(-1, -2);
        noteParams.topMargin = dp(4);
        noteParams.bottomMargin = dp(12);
        sheet.addView(note, noteParams);

        addAttachmentSheetAction(sheet, dialog, "image", "Photo or image",
                "PNG, JPEG, GIF, or WebP · up to 4 MB", this::chooseImageAttachment);
        addAttachmentSheetAction(sheet, dialog, "attach", "Text file",
                "TXT, Markdown, CSV, JSON, YAML, XML, or log · up to 48 KB", this::chooseTextAttachment);

        dialog.setContentView(sheet);
        dialog.setCanceledOnTouchOutside(true);
        dialog.setOnDismissListener(ignored -> {
            if (attachmentSheet == dialog) attachmentSheet = null;
        });
        attachmentSheet = dialog;
        preparePopup(dialog);
        dialog.show();
        Window window = dialog.getWindow();
        if (window != null) {
            window.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
            window.setGravity(Gravity.BOTTOM);
            window.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            android.view.WindowManager.LayoutParams params = window.getAttributes();
            params.dimAmount = 0.26f;
            window.setAttributes(params);
            window.addFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND);
        }
        animatePopupEntrance(dialog);
    }

    private void addAttachmentSheetAction(LinearLayout sheet, Dialog dialog, String iconName,
            String title, String detail, Runnable action) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(4), dp(8), dp(4), dp(8));
        row.setMinimumHeight(dp(72));
        row.setBackground(rippleRound(Color.TRANSPARENT, withAlpha(COLOR_TEXT, 24), UiTokens.RADIUS_LG));
        row.setFocusable(true);
        row.setClickable(true);
        row.setContentDescription(title + ". " + detail);

        FrameLayout iconSurface = new FrameLayout(this);
        iconSurface.setBackground(round(darkPalette ? COLOR_SURFACE_2 : Color.rgb(241, 242, 246),
                UiTokens.RADIUS_CAPSULE));
        LineIconView icon = new LineIconView(this, iconName);
        icon.setTint(COLOR_TEXT);
        iconSurface.addView(icon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        LinearLayout.LayoutParams iconParams = new LinearLayout.LayoutParams(dp(52), dp(52));
        iconParams.setMarginEnd(dp(16));
        row.addView(iconSurface, iconParams);

        LinearLayout labels = new LinearLayout(this);
        labels.setOrientation(LinearLayout.VERTICAL);
        TextView name = text(title, 16, COLOR_TEXT, true);
        labels.addView(name, new LinearLayout.LayoutParams(-1, -2));
        TextView description = text(detail, 12, COLOR_MUTED, false);
        description.setMaxLines(2);
        labels.addView(description, new LinearLayout.LayoutParams(-1, -2));
        row.addView(labels, new LinearLayout.LayoutParams(0, -2, 1));
        row.setOnClickListener(v -> {
            v.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK);
            dialog.dismiss();
            action.run();
        });
        sheet.addView(row, new LinearLayout.LayoutParams(-1, -2));
    }

    private void chooseImageAttachment() {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before adding file-backed attachments.");
            renderPage("project");
            return;
        }
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("image/*");
        startActivityForResult(intent, REQUEST_ATTACHMENT_IMAGE);
    }

    private void chooseTextAttachment() {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before adding file-backed attachments.");
            renderPage("project");
            return;
        }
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
        setStatusMessage(label);
        return true;
    }

    private void finishProjectOperation(String message) {
        dismissFolderImportProgressDialog();
        projectOperation = false;
        promptInput.setEnabled(true);
        sendButton.setEnabled(true);
        setStatusMessage("");
        toast(message);
    }
    private void setStatusMessage(String message) {
        if (status == null) return;
        String value = message == null ? "" : message.trim();
        status.setText(value);
        status.setVisibility(value.isEmpty() ? View.GONE : View.VISIBLE);
    }

    public void onAgentStatus(String code) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            applyAgentStatus(code);
        } else {
            runOnUiThread(() -> applyAgentStatus(code));
        }
    }

    private void applyAgentStatus(String code) {
        if (!busy || thinkingStatusLabel == null) return;
        String label;
        if ("reading_files".equals(code)) label = "Reading project files…";
        else if ("running_command".equals(code)) label = "Running a command…";
        else if ("updating_files".equals(code)) label = "Updating project files…";
        else if ("using_tool".equals(code)) label = "Using a project tool…";
        else if ("approval_required".equals(code)) label = "Waiting for approval…";
        else if ("responding".equals(code)) label = "Writing a response…";
        else if ("next_step".equals(code)) label = "Working through the next task step…";
        else return;
        thinkingStatusLabel.setText(label);
        if (thinkingIndicator != null) thinkingIndicator.setContentDescription("Dcode status: " + label);
    }

    private String projectPageStatusText() {
        if (projectWorkspaceBlocked) return projectStoragePermissionMissing()
                ? "Storage permission required · grant access, then connect a local Project folder."
                : "Local Project folder required · connect one before using agent or file operations.";
        if (pendingProjectTree != null) {
            return "Folder selected, not active yet. Tap “Use this folder directly” to make it the agent's actual working directory.";
        }
        if (pendingProjectZip != null) return "ZIP selected, not imported yet. Confirm below to merge its files into the active project.";
        if (projectTree == null) return "Using Dcode's app-private workspace · choose a local folder to work directly in your project.";
        return "Direct workspace · " + workspace.getAbsolutePath();
    }

    private boolean beginAttachmentProcessing() {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before adding file-backed attachments.");
            renderPage("project");
            return false;
        }
        return beginProjectOperation("ADDING ATTACHMENT…");
    }

    private void finishAttachmentProcessing(String message) {
        finishProjectOperation(message);
    }

    private void renderAttachmentTray() {
        if (attachmentPreviewTray == null) return;
        attachmentPreviewTray.removeAllViews();
        ViewParent parent = attachmentPreviewTray.getParent();
        if (parent instanceof View) ((View) parent).setVisibility(
                pendingImageAttachments.isEmpty() ? View.GONE : View.VISIBLE);
        for (File file : pendingImageAttachments) {
            FrameLayout card = new FrameLayout(this);
            card.setBackground(round(COLOR_SURFACE, UiTokens.RADIUS_MD));
            card.setClipToOutline(true);
            card.setContentDescription("Selected image attachment");
            ImageView preview = new ImageView(this);
            preview.setScaleType(ImageView.ScaleType.FIT_CENTER);
            Bitmap bitmap = decodeAttachmentPreview(file);
            if (bitmap != null) {
                preview.setImageBitmap(bitmap);
            } else {
                preview.setContentDescription("Selected image preview unavailable");
            }
            card.addView(preview, new FrameLayout.LayoutParams(-1, -1));
            FrameLayout removeTarget = new FrameLayout(this);
            removeTarget.setContentDescription("Remove selected image");
            removeTarget.setFocusable(true);
            TextView removeIcon = text("×", 18, COLOR_TEXT, true);
            removeIcon.setGravity(Gravity.CENTER);
            removeIcon.setBackground(rippleRound(COLOR_SURFACE_2,
                    withAlpha(COLOR_TEXT, 36), UiTokens.RADIUS_CAPSULE));
            removeTarget.addView(removeIcon,
                    new FrameLayout.LayoutParams(dp(30), dp(30), Gravity.CENTER));
            removeTarget.setOnClickListener(v -> {
                v.performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK);
                pendingImageAttachments.remove(file);
                renderAttachmentTray();
            });
            FrameLayout.LayoutParams removeParams = new FrameLayout.LayoutParams(
                    dp(UiTokens.TOUCH_TARGET), dp(UiTokens.TOUCH_TARGET), Gravity.TOP | Gravity.END);
            removeParams.setMargins(0, dp(2), dp(2), 0);
            card.addView(removeTarget, removeParams);
            LinearLayout.LayoutParams cardParams = new LinearLayout.LayoutParams(dp(104), dp(76));
            cardParams.setMarginEnd(dp(8));
            attachmentPreviewTray.addView(card, cardParams);
        }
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
                String safeBase = safeAttachmentBase(originalName);
                for (int attempt = 0; attempt < 100; attempt++) {
                    String storedName = AttachmentStorageName.create(System.currentTimeMillis(), safeBase, extension);
                    File candidate = new File(directory, storedName);
                    if (candidate.createNewFile()) {
                        destination = candidate;
                        break;
                    }
                }
                if (destination == null) throw new IllegalStateException("Could not reserve a unique image attachment file.");
                InputStream source = getContentResolver().openInputStream(uri);
                if (source == null) throw new IllegalStateException("The selected image could not be opened.");
                long bytes;
                try (InputStream input = source; OutputStream output = new BufferedOutputStream(new FileOutputStream(destination))) {
                    bytes = copyBounded(input, output, MAX_IMAGE_ATTACHMENT_BYTES);
                }
                if (bytes == 0) throw new IllegalArgumentException("The selected image is empty.");
                File attachedFile = destination;
                runOnUiThread(() -> {
                    if (isFinishing()) return;
                    pendingImageAttachments.add(attachedFile);
                    renderAttachmentTray();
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
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before importing a ZIP.");
            renderPage("project");
            return;
        }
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
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before exporting it.");
            renderPage("project");
            return;
        }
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
    protected void onResume() {
        super.onResume();
        if (projectTree != null && !projectWorkspaceBlocked && projectStoragePermissionMissing()) {
            blockUnavailableProject(getPreferences(MODE_PRIVATE),
                    "Android no longer grants storage access to the connected Project folder. Agent work is paused; grant access and reconnect the folder before continuing.");
            renderPage("project");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQUEST_STORAGE_ACCESS) {
            if (Build.VERSION.SDK_INT >= 30 && android.os.Environment.isExternalStorageManager()) {
                chooseProjectTree();
            } else {
                if (shouldBlockLocalProject(hasConfiguredLocalProject(), projectWorkspaceBlocked)) {
                    blockUnavailableProject(getPreferences(MODE_PRIVATE),
                            "All files access was not granted. Use the button below to open Settings, then choose a local Project folder. Dcode will not use its app-private workspace as a substitute.");
                    renderPage("project");
                }
                toast("Grant All files access, then connect a local Project folder.");
            }
            return;
        }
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
        if (resultCode != RESULT_OK || data == null || data.getData() == null) {
            if (requestCode == REQUEST_SESSION_EXPORT) pendingSessionExportIds.clear();
            return;
        }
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
        } else if (requestCode == REQUEST_SESSION_EXPORT) {
            exportSavedSessions(uri);
        }
    }

    private void importProject(Uri uri) {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before importing a ZIP.");
            renderPage("project");
            return;
        }
        if (!beginProjectOperation("IMPORTING ZIP…")) return;
        Uri previousTree = projectTree;
        worker.execute(() -> importProjectWorker(uri, previousTree));
    }

    private void importProjectWorker(Uri uri, Uri previousTree) {
        final boolean mergeIntoSelectedFolder = previousTree != null;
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
                boolean reservedPath = ProjectArchiveFiles.isReservedProjectPath(staging, destination);
                if (entry.isDirectory() && !reservedPath) {
                    if (!destination.mkdirs() && !destination.isDirectory()) {
                        throw new IllegalStateException("Could not create a project folder.");
                    }
                } else {
                    File parent = destination.getParentFile();
                    if (!reservedPath && parent != null && !parent.mkdirs() && !parent.isDirectory()) {
                        throw new IllegalStateException("Could not create a project folder.");
                    }
                    try (OutputStream output = reservedPath ? null
                            : new BufferedOutputStream(new FileOutputStream(destination))) {
                        int read;
                        while ((read = zip.read(buffer)) != -1) {
                            totalBytes += read;
                            if (totalBytes > MAX_IMPORT_BYTES) {
                                throw new IllegalArgumentException("Unpacked project exceeds the 256 MiB safety limit.");
                            }
                            if (output != null) output.write(buffer, 0, read);
                        }
                    }
                }
                zip.closeEntry();
            }
            if (entries == 0) {
                throw new IllegalArgumentException("The selected ZIP is empty.");
            }
            closeSession();
            sessionClosed = true;
            if (mergeIntoSelectedFolder) {
                mergeStagedFolderIntoWorkspace(staging, staging, workspace);
                if (!deleteRecursively(staging)) throw new IllegalStateException("ZIP contents were merged, but temporary import files could not be cleaned up.");
            } else {
                if (rollback.exists() && !deleteRecursively(rollback)) throw new IllegalStateException("Could not prepare project rollback.");
                if (workspace.exists() && !workspace.renameTo(rollback)) throw new IllegalStateException("Could not preserve the current project before import.");
                if (!staging.renameTo(workspace)) {
                    if (rollback.exists()) rollback.renameTo(workspace);
                    throw new IllegalStateException("Could not activate the imported project; the previous workspace was restored.");
                }
                deleteRecursively(rollback);
            }
            if (!mergeIntoSelectedFolder && previousTree != null) {
                getPreferences(MODE_PRIVATE).edit().remove(PREF_PROJECT_TREE_URI).remove(PREF_PROJECT_TREE_NAME).apply();
                workspaceManager.releaseTreePermission(previousTree);
            }
            final String importedName = mergeIntoSelectedFolder
                    ? projectName : "Imported project · " + Math.max(1, entries - 1) + " entries";
            runOnUiThread(() -> {
                if (isFinishing()) return;
                projectName = importedName;
                if (!mergeIntoSelectedFolder) projectTree = null;
                pendingProjectZip = null;
                updateProjectHeaderLabel();
                resetConversation();
                renderPage("project");
                createSession();
                finishProjectOperation(mergeIntoSelectedFolder
                        ? "ZIP files merged into the selected project folder; unrelated files were kept."
                        : "Project imported into app storage.");
            });
        } catch (Exception error) {
            deleteRecursively(staging);
            boolean restored = mergeIntoSelectedFolder
                    ? workspace.isDirectory()
                    : workspace.exists() || !rollback.exists() || rollback.renameTo(workspace);
            boolean reopenSession = sessionClosed && restored;
            final boolean reportPartialMerge = mergeIntoSelectedFolder && sessionClosed;
            runOnUiThread(() -> {
                if (isFinishing()) return;
                if (reopenSession) createSession();
                String message = "Import failed: " + error.getMessage();
                if (reportPartialMerge) {
                    message += " Some matching files may already have been replaced; files not in the ZIP were kept.";
                }
                if (!restored) message += " The previous project is still in rollback storage; close and reopen Dcode to retry recovery.";
                finishProjectOperation(message);
            });
        }
    }

    private void mergeStagedFolderIntoWorkspace(File stagingRoot, File sourceFolder, File workspaceRoot) throws Exception {
        File[] children = sourceFolder.listFiles();
        if (children == null) throw new java.io.IOException("Could not read the staged ZIP contents.");
        String canonicalRoot = workspaceRoot.getCanonicalPath();
        String rootPrefix = canonicalRoot + File.separator;
        for (File child : children) {
            String relative = stagingRoot.toURI().relativize(child.toURI()).getPath();
            if (relative.isEmpty() || relative.startsWith("/") || relative.contains("\\")) {
                throw new java.io.IOException("ZIP contains an unsafe path.");
            }
            if (ProjectArchiveFiles.isReservedProjectPath(relative)) continue;
            File destination = new File(workspaceRoot, relative);
            String absolute = destination.getAbsolutePath();
            String canonical = destination.getCanonicalPath();
            if (!canonical.equals(absolute) || !(canonical.equals(canonicalRoot) || canonical.startsWith(rootPrefix))) {
                throw new java.io.IOException("A project path resolves outside the selected folder; refusing to merge.");
            }
            if (child.isDirectory()) {
                if (destination.exists() && !destination.isDirectory()) {
                    throw new java.io.IOException("A project file conflicts with ZIP folder " + relative);
                }
                if (!destination.exists() && !destination.mkdirs()) {
                    throw new java.io.IOException("Could not create project folder " + relative);
                }
                mergeStagedFolderIntoWorkspace(stagingRoot, child, workspaceRoot);
            } else if (child.isFile()) {
                if (destination.exists() && !destination.isFile()) {
                    throw new java.io.IOException("A project folder conflicts with ZIP file " + relative);
                }
                copyProjectFileAtomically(child, destination);
            }
        }
    }

    private void copyProjectFileAtomically(File source, File destination) throws Exception {
        ProjectArchiveFiles.copyFileAtomicallyPreservingMode(source, destination);
    }

    private void exportProject(Uri uri) {
        if (projectWorkspaceBlocked) {
            toast("Reconnect the previously selected Project folder before exporting it.");
            renderPage("project");
            return;
        }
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
        File[] children = ProjectArchiveFiles.listChildren(folder);
        for (File child : children) {
            if (java.nio.file.Files.isSymbolicLink(child.toPath())) continue;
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
        return ProjectArchiveFiles.isReservedProjectPath(relative);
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

    public String runTermuxCommand(String command, String workingDirectory, long timeoutMillis) {
        return TermuxCommandBridge.run(this, command, workingDirectory, timeoutMillis);
    }

    public String startTermuxBroker(int port, String token, String workingDirectory) {
        return TermuxCommandBridge.startBroker(this, port, token, workingDirectory);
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
            showAnimatedDialog(dialog);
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
        if (Build.VERSION.SDK_INT >= 33 && backCallback != null) {
            getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(
                    (android.window.OnBackInvokedCallback) backCallback);
            backCallback = null;
        }
        removeThinkingIndicator();
        finishVoiceConversation();
        closeSession();
        projectSearchGeneration++;
        if (projectSearchDebouncer != null) {
            projectSearchHandler.removeCallbacks(projectSearchDebouncer);
            projectSearchDebouncer = null;
        }
        projectSearchHandler.removeCallbacksAndMessages(null);
        projectSearchWorker.shutdownNow();
        markdownImageWorker.shutdownNow();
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
