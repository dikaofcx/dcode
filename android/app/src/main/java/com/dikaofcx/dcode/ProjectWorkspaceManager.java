package com.dikaofcx.dcode;

import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.util.AtomicFile;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * SAF-backed project workspace operations. Run all methods on a worker thread.
 * No operation is automatic: syncBack() must be explicitly invoked by the UI.
 */
public final class ProjectWorkspaceManager {
    public static final int MAX_ENTRIES = 10_000;
    private static final long STORAGE_RECHECK_INTERVAL = 1024L * 1024L;

    private static final String[] CHILD_COLUMNS = {
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE
    };
    private static final String MIME_DIR = DocumentsContract.Document.MIME_TYPE_DIR;
    private final Context context;
    private final ContentResolver resolver;
    private final File stateDir;

    public interface ProgressListener {
        /** Called after an entry/byte operation; returning true requests cancellation. */
        boolean onProgress(int entries, long bytes, String relativePath);
    }

    public static class OperationResult {
        public final boolean success;
        public final String message;
        public final List<String> conflicts;
        public final File workspace;

        private OperationResult(boolean success, String message, List<String> conflicts, File workspace) {
            this.success = success;
            this.message = message;
            this.conflicts = Collections.unmodifiableList(new ArrayList<>(conflicts));
            this.workspace = workspace;
        }
        static OperationResult ok(String message, File workspace) {
            return new OperationResult(true, message, Collections.<String>emptyList(), workspace);
        }
        static OperationResult fail(String message) {
            return new OperationResult(false, message, Collections.<String>emptyList(), null);
        }
        static OperationResult conflict(List<String> conflicts) {
            return new OperationResult(false, "External files changed since import; nothing was written.", conflicts, null);
        }
    }

    public ProjectWorkspaceManager(Context context) {
        this.context = context.getApplicationContext();
        this.resolver = this.context.getContentResolver();
        this.stateDir = new File(this.context.getFilesDir(), "project-workspace-state");
    }

    /** Persist read/write tree permission for an ACTION_OPEN_DOCUMENT_TREE result. */
    public void persistTreePermission(Uri treeUri, int resultFlags) throws IOException {
        if (treeUri == null) throw new IOException("No tree URI was provided.");
        int flags = resultFlags & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        int required = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
        if ((flags & required) != required) throw new IOException("Tree must grant both read and write permission.");
        try {
            resolver.takePersistableUriPermission(treeUri, required);
        } catch (SecurityException e) {
            throw new IOException("Could not persist read/write tree permission.", e);
        }
    }

    /** True only when the exact tree URI still has both persisted capabilities. */
    public boolean hasReadWriteTreePermission(Uri treeUri) {
        if (treeUri == null) return false;
        for (android.content.UriPermission permission : resolver.getPersistedUriPermissions()) {
            if (treeUri.equals(permission.getUri())
                    && permission.isReadPermission() && permission.isWritePermission()) return true;
        }
        return false;
    }

    /** Release a no-longer-active tree grant and its private conflict baseline. */
    public void releaseTreePermission(Uri treeUri) {
        if (treeUri == null) return;
        int flags = 0;
        for (android.content.UriPermission permission : resolver.getPersistedUriPermissions()) {
            if (treeUri.equals(permission.getUri())) {
                if (permission.isReadPermission()) flags |= Intent.FLAG_GRANT_READ_URI_PERMISSION;
                if (permission.isWritePermission()) flags |= Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
                break;
            }
        }
        if (flags != 0) {
            try { resolver.releasePersistableUriPermission(treeUri, flags); }
            catch (SecurityException ignored) { }
        }
        File baseline = baselineFile(treeUri);
        if (baseline.exists()) baseline.delete();
    }

    /**
     * Recursively stream files into a sibling staging directory. There is no fixed byte ceiling;
     * free app storage is checked while copying. The destination is replaced only after a complete
     * import, and its previous contents are restored if activation fails.
     * The selected tree's SHA-256 baseline is privately stored after successful activation.
     */
    public OperationResult importTree(Uri treeUri, File destination, ProgressListener listener) {
        if (treeUri == null || destination == null) return OperationResult.fail("Tree and destination are required.");
        File parent = destination.getAbsoluteFile().getParentFile();
        if (parent == null || !parent.isDirectory()) return OperationResult.fail("Destination parent must already exist.");
        File stage = new File(parent, destination.getName() + ".stage-" + System.nanoTime());
        File backup = new File(parent, destination.getName() + ".backup-" + System.nanoTime());
        Scan scan = new Scan(listener, parent);
        try {
            scan.checkStorage(1, "selected folder");
            if (!stage.mkdir()) throw new IOException("Could not create staging directory.");
            Uri root = DocumentsContract.buildDocumentUriUsingTree(treeUri, DocumentsContract.getTreeDocumentId(treeUri));
            importDirectory(treeUri, root, stage, "", scan);
            scan.checkCancelled("finalizing import");
            if (destination.exists() && !destination.renameTo(backup)) throw new IOException("Could not stage the existing workspace.");
            if (!stage.renameTo(destination)) {
                if (backup.exists()) backup.renameTo(destination);
                throw new IOException("Could not activate imported workspace.");
            }
            try {
                writeBaseline(treeUri, scan.hashes);
            } catch (IOException e) {
                deleteRecursively(destination);
                if (backup.exists() && !backup.renameTo(destination)) {
                    throw new IOException("Baseline write failed and the previous workspace could not be restored.", e);
                }
                throw e;
            }
            deleteRecursively(backup);
            return OperationResult.ok("Project imported.", destination);
        } catch (Exception e) {
            deleteRecursively(stage);
            if (backup.exists() && !destination.exists()) backup.renameTo(destination);
            return OperationResult.fail(safeMessage(e));
        }
    }

    /**
     * Explicitly copy changed/new workspace files to the selected tree. Before writing anything,
     * the current tree is fully hashed and compared with the saved baseline; additions, changes,
     * and deletions in the source tree are all conflicts. Source-tree files are never deleted.
     * Provider errors during writing may leave a partial set of already-updated files.
     */
    public OperationResult syncBack(Uri treeUri, File workspace, ProgressListener listener) {
        if (treeUri == null || workspace == null || !workspace.isDirectory()) return OperationResult.fail("Tree and workspace directory are required.");
        try {
            Map<String, String> baseline = readBaseline(treeUri);
            if (baseline == null) return OperationResult.fail("No import baseline exists for this tree; re-import before syncing.");
            Scan external = new Scan(listener);
            Uri root = DocumentsContract.buildDocumentUriUsingTree(treeUri, DocumentsContract.getTreeDocumentId(treeUri));
            hashTree(treeUri, root, "", external);
            List<String> conflicts = compareMaps(baseline, external.hashes);
            if (!conflicts.isEmpty()) return OperationResult.conflict(conflicts);

            Map<String, String> local = hashLocalTree(workspace, listener);
            // Validate the entire write plan before issuing the first provider mutation.
            for (String path : local.keySet()) validateRelativePath(path);
            Map<String, Uri> docs = indexDocuments(treeUri, root, "", new HashSet<String>(), new Counter());
            for (Map.Entry<String, String> item : local.entrySet()) {
                checkCancelled(listener, 0, 0, item.getKey());
                String path = item.getKey();
                if (item.getValue().equals(baseline.get(path))) continue;
                if (DIRECTORY.equals(item.getValue())) {
                    createDocumentPath(treeUri, root, path, docs, MIME_DIR);
                    continue;
                }
                File source = localFile(workspace, path);
                Uri target = docs.get(path);
                if (target == null) target = createDocumentPath(treeUri, root, path, docs, "application/octet-stream");
                try (InputStream in = new BufferedInputStream(new FileInputStream(source));
                     OutputStream out = new BufferedOutputStream(resolver.openOutputStream(target, "wt"))) {
                    if (out == null) throw new IOException("Provider did not open output for " + path);
                    copyStream(in, out);
                }
            }
            // Refresh baseline only after successful completion; omitted local paths remain untouched externally.
            Scan refreshed = new Scan(listener);
            hashTree(treeUri, root, "", refreshed);
            writeBaseline(treeUri, refreshed.hashes);
            return OperationResult.ok("Workspace changes synced. External files were not deleted.", workspace);
        } catch (Exception e) {
            return OperationResult.fail(safeMessage(e));
        }
    }

    private void importDirectory(Uri tree, Uri dir, File target, String prefix, Scan scan) throws Exception {
        for (Child child : children(tree, dir)) {
            String path = join(prefix, child.name);
            validateName(child.name);
            if (isSkipped(path)) continue;
            scan.entry(path);
            if (MIME_DIR.equals(child.mime)) {
                scan.hashes.put(path, DIRECTORY);
                File out = new File(target, child.name);
                if (!out.mkdir()) throw new IOException("Could not create imported directory: " + path);
                importDirectory(tree, child.uri, out, path, scan);
            } else {
                File out = new File(target, child.name);
                scan.checkStorage(1, path);
                MessageDigest digest = sha256();
                try (InputStream in = new BufferedInputStream(resolver.openInputStream(child.uri));
                     OutputStream stream = new BufferedOutputStream(new FileOutputStream(out))) {
                    if (in == null) throw new IOException("Provider could not open " + path);
                    byte[] buf = new byte[32768]; int n;
                    while ((n = in.read(buf)) != -1) {
                        scan.addBytes(n, path); stream.write(buf, 0, n); digest.update(buf, 0, n);
                    }
                }
                scan.hashes.put(path, hex(digest.digest()));
            }
        }
    }

    private void hashTree(Uri tree, Uri dir, String prefix, Scan scan) throws Exception {
        for (Child child : children(tree, dir)) {
            String path = join(prefix, child.name); validateName(child.name);
            if (isSkipped(path)) continue;
            scan.entry(path);
            if (MIME_DIR.equals(child.mime)) {
                scan.hashes.put(path, DIRECTORY);
                hashTree(tree, child.uri, path, scan);
            }
            else {
                MessageDigest digest = sha256();
                try (InputStream in = new BufferedInputStream(resolver.openInputStream(child.uri))) {
                    if (in == null) throw new IOException("Provider could not read " + path);
                    byte[] buf = new byte[32768]; int n;
                    while ((n = in.read(buf)) != -1) { scan.addBytes(n, path); digest.update(buf, 0, n); }
                }
                scan.hashes.put(path, hex(digest.digest()));
            }
        }
    }

    private Map<String, Uri> indexDocuments(Uri tree, Uri dir, String prefix, Set<String> seen, Counter count) throws Exception {
        Map<String, Uri> result = new HashMap<>();
        for (Child child : children(tree, dir)) {
            String path = join(prefix, child.name); validateName(child.name);
            if (isSkipped(path)) continue;
            if (!seen.add(path) || ++count.value > MAX_ENTRIES) throw new IOException("Invalid or oversized external tree.");
            result.put(path, child.uri);
            if (MIME_DIR.equals(child.mime)) result.putAll(indexDocuments(tree, child.uri, path, seen, count));
        }
        return result;
    }

    private Uri createDocumentPath(Uri tree, Uri root, String path, Map<String, Uri> docs, String finalMime) throws Exception {
        Uri parent = root; String current = "";
        String[] parts = path.split("/");
        for (int i = 0; i < parts.length; i++) {
            current = join(current, parts[i]);
            Uri known = docs.get(current);
            if (known != null) { parent = known; continue; }
            String mime = i == parts.length - 1 ? finalMime : MIME_DIR;
            Uri created = DocumentsContract.createDocument(resolver, parent, mime, parts[i]);
            if (created == null) throw new IOException("Provider could not create " + current);
            docs.put(current, created); parent = created;
        }
        return parent;
    }

    private List<Child> children(Uri tree, Uri dir) throws Exception {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getDocumentId(dir));
        List<Child> list = new ArrayList<>();
        try (Cursor cursor = resolver.query(children, CHILD_COLUMNS, null, null, null)) {
            if (cursor == null) throw new IOException("Provider returned no directory listing.");
            while (cursor.moveToNext()) {
                String id = cursor.getString(0), name = cursor.getString(1), mime = cursor.getString(2);
                validateName(name);
                list.add(new Child(name, mime, DocumentsContract.buildDocumentUriUsingTree(tree, id)));
            }
        }
        return list;
    }

    private Map<String, String> hashLocalTree(File root, ProgressListener listener) throws Exception {
        Map<String, String> hashes = new HashMap<>(); Scan scan = new Scan(listener);
        walkLocal(root, root, "", hashes, scan); return hashes;
    }
    private void walkLocal(File root, File dir, String prefix, Map<String, String> hashes, Scan scan) throws Exception {
        File canonicalRoot = root.getCanonicalFile();
        File[] entries = dir.listFiles(); if (entries == null) throw new IOException("Cannot list workspace directory.");
        for (File f : entries) {
            String name = f.getName(); validateName(name); String path = join(prefix, name);
            if (isSkipped(path)) continue;
            File canonical = f.getCanonicalFile();
            if (!canonical.toPath().startsWith(canonicalRoot.toPath())) throw new IOException("Workspace symlink escapes workspace: " + path);
            scan.entry(path);
            if (f.isDirectory()) {
                hashes.put(path, DIRECTORY);
                walkLocal(root, f, path, hashes, scan);
            }
            else if (f.isFile()) {
                MessageDigest digest = sha256();
                try (InputStream in = new BufferedInputStream(new FileInputStream(f))) {
                    byte[] buf = new byte[32768]; int n;
                    while ((n = in.read(buf)) != -1) { scan.addBytes(n, path); digest.update(buf, 0, n); }
                }
                hashes.put(path, hex(digest.digest()));
            } else throw new IOException("Unsupported workspace entry: " + path);
        }
    }

    private File localFile(File root, String path) throws Exception {
        validateRelativePath(path); File f = new File(root, path).getCanonicalFile();
        if (!f.toPath().startsWith(root.getCanonicalFile().toPath())) throw new IOException("Unsafe workspace path.");
        return f;
    }
    private void writeBaseline(Uri tree, Map<String, String> hashes) throws IOException {
        if (!stateDir.exists() && !stateDir.mkdirs()) throw new IOException("Cannot create private state directory.");
        AtomicFile file = new AtomicFile(baselineFile(tree)); FileOutputStream out = null;
        try {
            out = file.startWrite();
            for (Map.Entry<String, String> e : hashes.entrySet()) {
                String line = android.util.Base64.encodeToString(e.getKey().getBytes(StandardCharsets.UTF_8), android.util.Base64.NO_WRAP) + " " + e.getValue() + "\n";
                out.write(line.getBytes(StandardCharsets.UTF_8));
            }
            file.finishWrite(out);
        } catch (IOException e) { if (out != null) file.failWrite(out); throw e; }
    }
    private Map<String, String> readBaseline(Uri tree) throws IOException {
        File f = baselineFile(tree); if (!f.isFile()) return null;
        Map<String, String> map = new HashMap<>();
        try (InputStream in = new FileInputStream(f); ByteArrayOutputStream bytes = new ByteArrayOutputStream()) {
            byte[] b = new byte[4096]; int n; while ((n = in.read(b)) != -1) bytes.write(b, 0, n);
            for (String line : new String(bytes.toByteArray(), StandardCharsets.UTF_8).split("\\n")) {
                int ix = line.lastIndexOf(' '); if (ix <= 0) continue;
                String key = new String(android.util.Base64.decode(line.substring(0, ix), android.util.Base64.DEFAULT), StandardCharsets.UTF_8);
                validateRelativePath(key); map.put(key, line.substring(ix + 1));
            }
        } catch (IllegalArgumentException e) { throw new IOException("Private baseline is malformed.", e); }
        return map;
    }
    private File baselineFile(Uri tree) { return new File(stateDir, sha256Hex(tree.toString()) + ".baseline"); }
    private static List<String> compareMaps(Map<String, String> expected, Map<String, String> actual) {
        Set<String> all = new HashSet<>(expected.keySet()); all.addAll(actual.keySet()); List<String> conflicts = new ArrayList<>();
        for (String p : all) if (!equal(expected.get(p), actual.get(p))) conflicts.add(p);
        Collections.sort(conflicts); return conflicts;
    }
    private static boolean equal(Object a, Object b) { return a == null ? b == null : a.equals(b); }
    private static final String DIRECTORY = "D";
    private static void validateRelativePath(String path) throws IOException {
        if (path == null || path.isEmpty() || path.startsWith("/") || path.indexOf('\\') >= 0) throw new IOException("Unsafe relative path.");
        for (String part : path.split("/", -1)) validateName(part);
    }
    private static void validateName(String name) throws IOException {
        if (name == null || name.isEmpty() || name.equals(".") || name.equals("..") || name.indexOf('/') >= 0 || name.indexOf('\\') >= 0 || name.indexOf('\0') >= 0 || name.indexOf(':') >= 0) throw new IOException("Unsafe file or directory name.");
    }
    private static boolean isSkipped(String p) {
        return p.equals(".git") || p.startsWith(".git/") || p.equals(".dcode/sessions") || p.startsWith(".dcode/sessions/") || p.equals(".dcode/rewind") || p.startsWith(".dcode/rewind/") || p.equals(".dcode/processes") || p.startsWith(".dcode/processes/") || p.equals(".dcode/index.json");
    }
    private static String join(String a, String b) { return a.isEmpty() ? b : a + "/" + b; }
    private static MessageDigest sha256() throws Exception { return MessageDigest.getInstance("SHA-256"); }
    private static String sha256Hex(String s) { try { return hex(sha256().digest(s.getBytes(StandardCharsets.UTF_8))); } catch (Exception e) { throw new IllegalStateException(e); } }
    private static String hex(byte[] bytes) { StringBuilder b = new StringBuilder(); for (byte v : bytes) b.append(String.format(java.util.Locale.ROOT, "%02x", v & 0xff)); return b.toString(); }
    private static void copyStream(InputStream in, OutputStream out) throws IOException {
        byte[] b = new byte[32768];
        int n;
        while ((n = in.read(b)) != -1) out.write(b, 0, n);
    }
    private static void checkCancelled(ProgressListener l, int e, long b, String p) throws IOException { if (l != null && l.onProgress(e, b, p)) throw new IOException("Operation cancelled."); }
    private static void deleteRecursively(File f) { if (f == null || !f.exists()) return; File[] children = f.listFiles(); if (children != null) for (File c : children) deleteRecursively(c); f.delete(); }
    private static String safeMessage(Exception e) {
        String message = e.getMessage();
        if (message == null) return "Storage operation failed.";
        String lower = message.toLowerCase(java.util.Locale.ROOT);
        if (lower.contains("no space left") || lower.contains("enospc")) {
            return "Not enough free device storage to complete the operation. Free storage and retry.";
        }
        return message;
    }
    private static String formatBytes(long bytes) {
        if (bytes < 1024L) return bytes + " B";
        String[] units = {"KiB", "MiB", "GiB", "TiB"};
        double value = bytes;
        int unit = -1;
        do { value /= 1024.0; unit++; } while (value >= 1024.0 && unit < units.length - 1);
        return String.format(java.util.Locale.ROOT, "%.1f %s", value, units[unit]);
    }

    private static final class Child { final String name, mime; final Uri uri; Child(String n, String m, Uri u) { name=n; mime=m; uri=u; } }
    private static final class Counter { int value; }
    private static final class Scan {
        int entries; long bytes; final Map<String, String> hashes = new HashMap<>();
        final Set<String> paths = new HashSet<>(); final ProgressListener listener; final File storageRoot;
        long nextStorageCheckBytes;
        Scan(ProgressListener l) { this(l, null); }
        Scan(ProgressListener l, File root) { listener=l; storageRoot=root; }
        void checkStorage(long needed, String p) throws IOException {
            if (storageRoot == null) return;
            long available = storageRoot.getUsableSpace();
            if (available < needed) {
                throw new IOException("Not enough free device storage to import " + p + " (" + formatBytes(available) + " available). Free storage and retry.");
            }
            long interval = Math.min(STORAGE_RECHECK_INTERVAL, Math.max(32L * 1024L, available / 4L));
            nextStorageCheckBytes = bytes > Long.MAX_VALUE - interval ? Long.MAX_VALUE : bytes + interval;
        }
        void checkCancelled(String p) throws IOException { ProjectWorkspaceManager.checkCancelled(listener, entries, bytes, p); }
        void entry(String p) throws IOException {
            if (!paths.add(p)) throw new IOException("Duplicate relative path in tree: " + p);
            if (++entries > MAX_ENTRIES) throw new IOException("Tree exceeds 10,000 entries.");
            ProjectWorkspaceManager.checkCancelled(listener, entries, bytes, p);
        }
        void addBytes(long n, String p) throws IOException {
            if (n < 0 || bytes > Long.MAX_VALUE - n) throw new IOException("Project size exceeds the supported storage range.");
            if (storageRoot != null && bytes + n >= nextStorageCheckBytes) checkStorage(n, p);
            bytes += n;
            ProjectWorkspaceManager.checkCancelled(listener, entries, bytes, p);
        }
    }
}
