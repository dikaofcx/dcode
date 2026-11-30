package com.dikaofcx.dcode;

import android.content.Context;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;

import java.io.File;
import java.io.IOException;

/** Resolves supported external-storage SAF tree URIs to their existing local filesystem paths. */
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

    /** Resolve a SAF document ID against the matching mounted external-storage volume. */
    private static File resolveId(Context context, String documentId) throws IOException {
        String volume = LocalProjectPathMapper.volumeId(documentId);
        if (volume == null) return null;
        File root = findVolumeRoot(context, volume);
        if (root == null) return null;
        return LocalProjectPathMapper.map(root, documentId);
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
