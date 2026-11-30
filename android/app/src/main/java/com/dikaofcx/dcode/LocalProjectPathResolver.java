package com.dikaofcx.dcode;

import android.content.Context;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;

import java.io.File;
import java.io.IOException;
import java.util.Locale;

/** Resolves external-storage SAF tree URIs to safe local filesystem paths. */
public final class LocalProjectPathResolver {
    private static final String AUTHORITY = "com.android.externalstorage.documents";

    private LocalProjectPathResolver() { }

    /** Returns null for unsupported providers or malformed/unsafe identifiers. */
    public static File resolve(Context context, Uri treeUri) throws IOException {
        if (context == null || treeUri == null || !AUTHORITY.equals(treeUri.getAuthority())
                || !DocumentsContract.isTreeUri(treeUri)) return null;
        String treeId;
        try {
            treeId = DocumentsContract.getTreeDocumentId(treeUri);
        } catch (RuntimeException e) {
            return null;
        }
        return resolveId(context, treeId);
    }

    /** Resolve a tree document id (volume:relative/path), primarily useful for validation/testing. */
    private static File resolveId(Context context, String documentId) throws IOException {
        if (documentId == null) return null;
        int colon = documentId.indexOf(':');
        if (colon <= 0 || colon != documentId.lastIndexOf(':')) return null;
        String volume = documentId.substring(0, colon);
        String relative = documentId.substring(colon + 1);
        if (!validVolume(volume) || !validRelativePath(relative)) return null;

        File root = findVolumeRoot(context, volume);
        if (root == null) return null;
        File canonicalRoot = root.getCanonicalFile();
        File selected = canonicalRoot;
        if (!relative.isEmpty()) {
            java.nio.file.Path cursor = canonicalRoot.toPath();
            for (String part : relative.split("/")) {
                cursor = cursor.resolve(part);
                if (java.nio.file.Files.isSymbolicLink(cursor)) return null;
            }
            selected = cursor.toFile().getCanonicalFile();
        }
        String rootPath = canonicalRoot.getPath();
        String selectedPath = selected.getPath();
        if (!selectedPath.equals(rootPath) && !selectedPath.startsWith(rootPath + File.separator)) return null;
        if (isProtectedPath(canonicalRoot, selected)) return null;
        return selected;
    }

    private static boolean validVolume(String volume) {
        if (volume.isEmpty() || volume.indexOf('/') >= 0 || volume.indexOf('\\') >= 0
                || volume.indexOf('\0') >= 0 || volume.indexOf(':') >= 0
                || ".".equals(volume) || "..".equals(volume)) return false;
        return "primary".equalsIgnoreCase(volume) || isSimpleToken(volume);
    }

    private static boolean isSimpleToken(String value) {
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (!(Character.isLetterOrDigit(c) || c == '-' || c == '_')) return false;
        }
        return true;
    }

    private static boolean validRelativePath(String path) {
        if (path.isEmpty()) return true;
        if (path.startsWith("/") || path.endsWith("/")) return false;
        String[] parts = path.split("/", -1);
        for (String part : parts) {
            if (part.isEmpty() || ".".equals(part) || "..".equals(part)
                    || part.indexOf('\\') >= 0 || part.indexOf('\0') >= 0 || part.indexOf(':') >= 0) return false;
        }
        return true;
    }

    private static File findVolumeRoot(Context context, String volume) throws IOException {
        if ("primary".equalsIgnoreCase(volume)) {
            File primary = Environment.getExternalStorageDirectory();
            if (primary != null && primary.isDirectory()) return primary;
            return null;
        }
        File[] dirs = context.getExternalFilesDirs(null);
        if (dirs == null) return null;
        for (File appDir : dirs) {
            if (appDir == null) continue;
            File canonical = appDir.getCanonicalFile();
            String path = canonical.getPath();
            String marker = File.separator + "Android" + File.separator + "data" + File.separator;
            int index = path.indexOf(marker);
            if (index <= 0) continue;
            File candidate = new File(path.substring(0, index)).getCanonicalFile();
            String basename = candidate.getName();
            if (volume.equalsIgnoreCase(basename) && candidate.isDirectory()) return candidate;
        }
        return null;
    }

    private static boolean isProtectedPath(File root, File selected) {
        String rootPath = root.getPath();
        String path = selected.getPath();
        if (!path.equals(rootPath) && !path.startsWith(rootPath + File.separator)) return true;
        String relative = path.length() == rootPath.length() ? "" : path.substring(rootPath.length() + 1);
        String lower = relative.toLowerCase(Locale.ROOT);
        return lower.equals("android/data") || lower.startsWith("android/data/")
                || lower.equals("android/obb") || lower.startsWith("android/obb/");
    }

    /** Resolve with clear access/setup errors; unsupported providers return null. */
    public static File resolveWithAccessCheck(Context context, Uri treeUri) throws IOException {
        if (context == null || treeUri == null || !AUTHORITY.equals(treeUri.getAuthority())
                || !DocumentsContract.isTreeUri(treeUri)) return null;
        if (Build.VERSION.SDK_INT >= 30) {
            if (!Environment.isExternalStorageManager()) {
                throw new IOException("Allow all files access for this app in Android Settings, then try again.");
            }
        } else if (context.checkSelfPermission(android.Manifest.permission.READ_EXTERNAL_STORAGE)
                != android.content.pm.PackageManager.PERMISSION_GRANTED
                || context.checkSelfPermission(android.Manifest.permission.WRITE_EXTERNAL_STORAGE)
                != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            throw new IOException("Grant the app both read and write external-storage permissions, then try again.");
        }
        File result = resolve(context, treeUri);
        if (result == null) throw new IOException("This storage volume or folder cannot be accessed as a local external-storage path.");
        if (!result.isDirectory()) throw new IOException("The selected Project folder is no longer available as a local directory.");
        return result;
    }

    /** Friendly volume/folder label for a valid external-storage tree URI. */
    public static String getDisplayName(Context context, Uri treeUri) {
        if (context == null || treeUri == null || !AUTHORITY.equals(treeUri.getAuthority())
                || !DocumentsContract.isTreeUri(treeUri)) return null;
        try {
            String id = DocumentsContract.getTreeDocumentId(treeUri);
            int colon = id.indexOf(':');
            if (colon <= 0) return null;
            String relative = id.substring(colon + 1);
            return relative.isEmpty() ? ("primary".equalsIgnoreCase(id.substring(0, colon)) ? "Internal storage" : id.substring(0, colon))
                    : new File(relative).getName();
        } catch (RuntimeException e) {
            return null;
        }
    }
}
