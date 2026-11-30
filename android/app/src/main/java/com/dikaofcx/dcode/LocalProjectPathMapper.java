package com.dikaofcx.dcode;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.util.Locale;

/** Maps a supported external-storage SAF document ID to its existing local filesystem path. */
final class LocalProjectPathMapper {
    private LocalProjectPathMapper() { }

    /** Returns the volume portion of a SAF document ID, or null when its structure is unsafe. */
    static String volumeId(String documentId) {
        if (documentId == null) return null;
        int colon = documentId.indexOf(':');
        if (colon <= 0 || colon != documentId.lastIndexOf(':')) return null;
        String volume = documentId.substring(0, colon);
        return validVolume(volume) ? volume : null;
    }

    /**
     * Resolves a SAF document ID beneath its mounted volume root without copying any data.
     * Returns null for malformed IDs, path escapes, symlinks, or protected Android directories.
     */
    static File map(File volumeRoot, String documentId) throws IOException {
        String volume = volumeId(documentId);
        if (volumeRoot == null || volume == null) return null;

        int colon = documentId.indexOf(':');
        String relative = documentId.substring(colon + 1);
        if (!validRelativePath(relative)) return null;

        File canonicalRoot = volumeRoot.getCanonicalFile();
        File selected = canonicalRoot;
        if (!relative.isEmpty()) {
            java.nio.file.Path cursor = canonicalRoot.toPath();
            for (String part : relative.split("/")) {
                cursor = cursor.resolve(part);
                if (Files.isSymbolicLink(cursor)) return null;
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

    private static boolean isProtectedPath(File root, File selected) {
        String rootPath = root.getPath();
        String path = selected.getPath();
        if (!path.equals(rootPath) && !path.startsWith(rootPath + File.separator)) return true;
        String relative = path.length() == rootPath.length() ? "" : path.substring(rootPath.length() + 1);
        String lower = relative.toLowerCase(Locale.ROOT);
        return lower.equals("android/data") || lower.startsWith("android/data/")
                || lower.equals("android/obb") || lower.startsWith("android/obb/");
    }
}
