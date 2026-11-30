package com.dikaofcx.dcode;

import android.content.Context;
import android.graphics.Typeface;
import android.system.Os;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.app.AlertDialog;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Comparator;

/** A compact file browser/editor operating directly within one project directory. */
public class ProjectFileBrowserView extends LinearLayout {
    private static final int MAX_TEXT_BYTES = 1024 * 1024;
    private final File root;
    private File current;
    private final LinearLayout breadcrumb;
    private final LinearLayout listing;
    private final TextView status;

    public ProjectFileBrowserView(Context context, File projectRoot) throws IOException {
        super(context);
        if (projectRoot == null) throw new IllegalArgumentException("Project root is required");
        root = projectRoot.getCanonicalFile();
        if (!root.isDirectory()) throw new IllegalArgumentException("Project root must be an existing directory");
        current = root;
        setOrientation(VERTICAL);
        setPadding(dp(8), dp(6), dp(8), dp(6));

        LinearLayout actions = new LinearLayout(context);
        actions.setOrientation(VERTICAL);
        addActionRow(actions, "Back", this::goBack, "New file", () -> promptCreate(false));
        addActionRow(actions, "New folder", () -> promptCreate(true), "Refresh", this::refresh);
        addView(actions, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT));

        breadcrumb = new LinearLayout(context);
        breadcrumb.setOrientation(HORIZONTAL);
        ScrollView crumbScroll = new ScrollView(context);
        crumbScroll.setHorizontalScrollBarEnabled(true);
        crumbScroll.addView(breadcrumb);
        addView(crumbScroll, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(52)));

        status = new TextView(context);
        status.setTextSize(13);
        addView(status, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT));
        ScrollView scroll = new ScrollView(context);
        listing = new LinearLayout(context);
        listing.setOrientation(VERTICAL);
        scroll.addView(listing);
        addView(scroll, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        refresh();
    }

    public void refresh() {
        try {
            current = safe(current);
            if (!current.isDirectory()) current = current.getParentFile() == null ? root : current.getParentFile();
            renderBreadcrumbs();
            listing.removeAllViews();
            File[] files = current.listFiles();
            if (files == null) throw new IOException("Unable to list this folder");
            Arrays.sort(files, Comparator.comparing((File f) -> !f.isDirectory()).thenComparing(File::getName, String.CASE_INSENSITIVE_ORDER));
            for (File file : files) {
                File safeFile;
                try { safeFile = safe(file); } catch (IOException e) { continue; }
                addEntry(safeFile);
            }
            status.setText(current.getAbsolutePath());
        } catch (Exception e) {
            showError("Refresh failed", e);
        }
    }

    public void openRelativeFile(String relativePath) throws IOException {
        if (relativePath == null || relativePath.trim().isEmpty()) {
            throw new IOException("Search result path is empty.");
        }
        File file = safe(new File(root, relativePath));
        if (!file.isFile()) throw new IOException("Search result is no longer a regular file.");
        current = file.getParentFile() == null ? root : file.getParentFile();
        refresh();
        inspect(file);
    }

    private void addEntry(File file) {
        LinearLayout row = new LinearLayout(getContext());
        row.setOrientation(HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        TextView name = new TextView(getContext());
        name.setText((file.isDirectory() ? "▸  " : "") + file.getName());
        name.setTextSize(16);
        name.setGravity(Gravity.CENTER_VERTICAL);
        name.setPadding(dp(8), 0, dp(4), 0);
        name.setMinHeight(dp(52));
        row.addView(name, new LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
        name.setOnClickListener(v -> {
            if (file.isDirectory()) { current = file; refresh(); }
            else inspect(file);
        });
        Button more = button("⋮");
        more.setContentDescription("Actions for " + file.getName());
        more.setOnClickListener(v -> showFileActions(file));
        row.addView(more, new LayoutParams(dp(52), dp(52)));
        listing.addView(row, new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT));
        TextView meta = new TextView(getContext());
        meta.setText(file.isDirectory() ? "Folder" : file.length() + " bytes  ·  " + (isTextName(file.getName()) ? "text candidate" : "file details available"));
        meta.setTextSize(12);
        meta.setPadding(dp(16), 0, dp(8), dp(6));
        listing.addView(meta);
    }

    private void renderBreadcrumbs() throws IOException {
        breadcrumb.removeAllViews();
        Button rootButton = button("Project");
        rootButton.setSingleLine(true);
        rootButton.setMaxWidth(dp(176));
        rootButton.setOnClickListener(v -> { current = root; refresh(); });
        breadcrumb.addView(rootButton);
        File cursor = root;
        String relative = relativePath(current);
        if (!relative.isEmpty()) {
            for (String part : relative.split("/")) {
                cursor = new File(cursor, part).getCanonicalFile();
                final File target = cursor;
                Button crumb = button(part);
                crumb.setSingleLine(true);
                crumb.setMaxWidth(dp(176));
                crumb.setOnClickListener(v -> { current = target; refresh(); });
                breadcrumb.addView(crumb);
            }
        }
    }

    private void goBack() {
        if (!current.equals(root)) { current = current.getParentFile(); refresh(); }
    }

    private void showFileActions(File file) {
        String[] actions = file.isDirectory() ? new String[]{"Open", "Rename", "Delete"} : new String[]{"Open / inspect", "Rename", "Delete"};
        new AlertDialog.Builder(getContext()).setTitle(file.getName()).setItems(actions, (d, which) -> {
            if (which == 0) { if (file.isDirectory()) { current = file; refresh(); } else inspect(file); }
            else if (which == 1) promptRename(file);
            else confirmDelete(file);
        }).show();
    }

    private void inspect(File file) {
        try {
            file = safe(file);
            if (!file.isFile()) throw new IOException("Not a regular file");
            long length = file.length();
            if (length > MAX_TEXT_BYTES) { showDetails(file, "File exceeds 1 MiB; text preview/editing is unavailable.\nSize: " + length + " bytes"); return; }
            byte[] bytes = readBounded(file);
            if (containsBinary(bytes)) { showDetails(file, "Non-text file\nSize: " + length + " bytes\nLast modified: " + file.lastModified()); return; }
            String text;
            try {
                text = StandardCharsets.UTF_8.newDecoder()
                        .onMalformedInput(CodingErrorAction.REPORT)
                        .onUnmappableCharacter(CodingErrorAction.REPORT)
                        .decode(ByteBuffer.wrap(bytes)).toString();
            } catch (CharacterCodingException invalidUtf8) {
                showDetails(file, "File is not valid UTF-8 text; editing is disabled to avoid changing its bytes.\nSize: " + length + " bytes");
                return;
            }
            showEditor(file, text, bytes);
        } catch (Exception e) { showError("Unable to open file", e); }
    }

    private void showEditor(File file, String initialText, byte[] originalBytes) {
        EditText editor = new EditText(getContext());
        editor.setText(initialText);
        editor.setGravity(Gravity.TOP | Gravity.START);
        editor.setTypeface(Typeface.MONOSPACE);
        editor.setTextSize(14);
        editor.setMinLines(10);
        editor.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        ScrollView scroll = new ScrollView(getContext());
        scroll.addView(editor);
        AlertDialog dialog = new AlertDialog.Builder(getContext()).setTitle(file.getName()).setView(scroll)
                .setPositiveButton("Save", null)
                .setNeutralButton("Details", (detailsDialog, which) -> showDetails(file, file.length() + " bytes\nLast modified: " + file.lastModified()))
                .setNegativeButton("Close", null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            if (saveText(file, editor.getText().toString(), originalBytes)) dialog.dismiss();
        }));
        dialog.show();
    }

    private boolean saveText(File file, String text, byte[] originalBytes) {
        File temp = null;
        try {
            file = safe(file);
            byte[] currentBytes = readBounded(file);
            if (!Arrays.equals(currentBytes, originalBytes)) {
                throw new IOException("File changed on disk since it was opened. Your edits were not saved; close and reopen the file to review the latest version.");
            }
            // Fail closed if mode inspection/preservation is unavailable; replacement must not
            // silently turn an executable/private file into a temp file's default permissions.
            int mode = Os.stat(file.getPath()).st_mode & 07777;
            byte[] data = text.getBytes(StandardCharsets.UTF_8);
            if (data.length > MAX_TEXT_BYTES) throw new IOException("Text files are limited to 1 MiB.");
            temp = File.createTempFile(".dcode-", ".tmp", file.getParentFile());
            try (FileOutputStream out = new FileOutputStream(temp)) { out.write(data); out.getFD().sync(); }
            Os.chmod(temp.getPath(), mode);
            if (!Arrays.equals(readBounded(file), originalBytes)) {
                throw new IOException("File changed on disk since it was opened. Your edits were not saved; close and reopen the file to review the latest version.");
            }
            if (!temp.renameTo(file)) {
                File backup = new File(file.getParentFile(), file.getName() + ".dcode-backup");
                if (backup.exists() || !file.renameTo(backup)) throw new IOException("Could not safely replace the file.");
                if (!temp.renameTo(file)) { backup.renameTo(file); throw new IOException("Save failed; original file restored where possible."); }
                if (!backup.delete()) backup.deleteOnExit();
            }
            refresh();
            return true;
        } catch (Exception e) { showError("Save failed", e); return false; }
        finally { if (temp != null && temp.exists()) temp.delete(); }
    }

    private void promptCreate(boolean folder) {
        EditText input = singleLineInput(folder ? "Folder name" : "File name");
        new AlertDialog.Builder(getContext()).setTitle(folder ? "Create folder" : "Create file").setView(input)
                .setPositiveButton("Create", (d, w) -> {
                    try {
                        File target = safeChild(current, input.getText().toString());
                        if (target.exists()) throw new IOException("An item with that name already exists.");
                        boolean ok = folder ? target.mkdir() : target.createNewFile();
                        if (!ok) throw new IOException("Could not create item.");
                        refresh();
                        if (!folder) inspect(target);
                    } catch (Exception e) { showError("Create failed", e); }
                }).setNegativeButton("Cancel", null).show();
    }

    private void promptRename(File file) {
        EditText input = singleLineInput(file.getName());
        new AlertDialog.Builder(getContext()).setTitle("Rename").setView(input)
                .setPositiveButton("Rename", (d, w) -> {
                    try {
                        File target = safeChild(file.getParentFile(), input.getText().toString());
                        if (target.equals(file)) return;
                        if (target.exists()) throw new IOException("An item with that name already exists.");
                        if (!file.renameTo(target)) throw new IOException("Rename failed.");
                        refresh();
                    } catch (Exception e) { showError("Rename failed", e); }
                }).setNegativeButton("Cancel", null).show();
    }

    private void confirmDelete(File file) {
        new AlertDialog.Builder(getContext()).setTitle("Delete " + file.getName() + "?")
                .setMessage("This permanently deletes this item. Folders must be empty; deletion is not recursive.")
                .setNegativeButton("Cancel", null).setPositiveButton("Delete", (d, w) -> {
                    try {
                        File target = safe(file);
                        if (target.isDirectory() && target.list() != null && target.list().length > 0) throw new IOException("Folder is not empty; recursive deletion is not supported.");
                        if (!target.delete()) throw new IOException("Delete failed.");
                        refresh();
                    } catch (Exception e) { showError("Delete failed", e); }
                }).show();
    }

    private void showDetails(File file, String details) {
        new AlertDialog.Builder(getContext()).setTitle(file.getName()).setMessage(details)
                .setPositiveButton("OK", null).setNeutralButton("Rename", (d, w) -> promptRename(file))
                .setNegativeButton("Delete", (d, w) -> confirmDelete(file)).show();
    }

    private EditText singleLineInput(String value) {
        EditText input = new EditText(getContext());
        input.setSingleLine(true);
        input.setText(value);
        input.setPadding(dp(16), dp(10), dp(16), dp(10));
        return input;
    }

    private File safeChild(File parent, String name) throws IOException {
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..") || name.contains("/") || name.contains("\\") || name.indexOf('\0') >= 0) throw new IOException("Enter a simple, valid file name.");
        return safe(new File(parent, name));
    }

    private File safe(File candidate) throws IOException {
        Path rootPath = root.toPath();
        Path suppliedPath = candidate.getAbsoluteFile().toPath();
        for (Path part : suppliedPath) {
            if ("..".equals(part.toString())) throw new IOException("Path escapes the project folder.");
        }
        Path normalizedPath = suppliedPath.normalize();
        if (!normalizedPath.startsWith(rootPath)) throw new IOException("Path escapes the project folder.");
        Path cursor = rootPath;
        for (Path part : rootPath.relativize(normalizedPath)) {
            cursor = cursor.resolve(part);
            if (Files.isSymbolicLink(cursor)) throw new IOException("Symbolic links are not supported.");
        }
        File canonical = normalizedPath.toFile().getCanonicalFile();
        if (!canonical.toPath().startsWith(rootPath)) throw new IOException("Path escapes the project folder.");
        return canonical;
    }

    private String relativePath(File file) throws IOException {
        File canonical = safe(file);
        if (canonical.equals(root)) return "";
        return canonical.getPath().substring(root.getPath().length() + 1).replace(File.separatorChar, '/');
    }

    private static byte[] readBounded(File file) throws IOException {
        try (FileInputStream in = new FileInputStream(file); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[8192]; int count;
            while ((count = in.read(buffer)) != -1) {
                if (out.size() + count > MAX_TEXT_BYTES) throw new IOException("File exceeds 1 MiB.");
                out.write(buffer, 0, count);
            }
            return out.toByteArray();
        }
    }

    private static boolean containsBinary(byte[] bytes) {
        for (byte b : bytes) if (b == 0) return true;
        return false;
    }

    private static boolean isTextName(String name) {
        String n = name.toLowerCase(java.util.Locale.ROOT);
        return n.endsWith(".txt") || n.endsWith(".md") || n.endsWith(".json") || n.endsWith(".java") || n.endsWith(".xml") || n.endsWith(".html") || n.endsWith(".css") || n.endsWith(".js") || n.endsWith(".py") || n.endsWith(".yml") || n.endsWith(".yaml");
    }

    private Button button(String label) {
        Button b = new Button(getContext());
        b.setText(label);
        b.setContentDescription(label);
        b.setAllCaps(false);
        b.setGravity(Gravity.CENTER);
        b.setMaxLines(2);
        b.setEllipsize(android.text.TextUtils.TruncateAt.END);
        b.setPadding(dp(8), dp(8), dp(8), dp(8));
        b.setMinHeight(dp(52));
        b.setMinimumHeight(dp(52));
        b.setMinWidth(dp(52));
        b.setMinimumWidth(dp(52));
        return b;
    }

    private void addAction(LinearLayout parent, String label, Runnable action) {
        Button b = button(label);
        b.setOnClickListener(v -> action.run());
        parent.addView(b, new LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
    }

    private void addActionRow(LinearLayout parent, String firstLabel, Runnable firstAction,
                              String secondLabel, Runnable secondAction) {
        LinearLayout row = new LinearLayout(getContext());
        row.setOrientation(HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        addAction(row, firstLabel, firstAction);
        addAction(row, secondLabel, secondAction);
        LayoutParams rowParams = new LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        rowParams.bottomMargin = dp(4);
        parent.addView(row, rowParams);
    }

    private int dp(int value) { return (int) (value * getResources().getDisplayMetrics().density + 0.5f); }

    private void showError(String title, Exception e) {
        String message = e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage();
        status.setText(title + ": " + message);
        new AlertDialog.Builder(getContext()).setTitle(title).setMessage(message).setPositiveButton("OK", null).show();
    }
}
