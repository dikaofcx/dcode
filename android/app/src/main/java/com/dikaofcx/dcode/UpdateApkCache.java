package com.dikaofcx.dcode;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.util.regex.Pattern;

/** Safely prunes versioned APKs downloaded by the in-app beta updater. */
public final class UpdateApkCache {
    private static final Pattern UPDATE_APK_NAME = Pattern.compile("dcode-beta-[0-9]+\\.apk");

    private UpdateApkCache() {}

    /** Removes obsolete updater APKs while keeping the validated APK pending for install or retry. */
    public static int pruneUpdateApks(File cacheDir, String keepPath) {
        File canonicalCache = canonicalCacheDirectory(cacheDir);
        if (canonicalCache == null || keepPath == null || keepPath.isEmpty()) return 0;
        File keep = validatedCachedApk(canonicalCache, new File(keepPath));
        if (keep == null) return 0;

        File[] candidates = canonicalCache.listFiles();
        if (candidates == null) return 0;
        int deleted = 0;
        for (File candidate : candidates) {
            if (!isUpdateApkName(candidate.getName())) continue;
            File apk = validatedCachedApk(canonicalCache, candidate);
            if (apk == null || apk.equals(keep)) continue;
            if (apk.delete()) deleted++;
        }
        return deleted;
    }

    /** Deletes only the versioned APK inside this cache that Android confirmed as installed. */
    public static boolean deleteInstalledApk(File cacheDir, String apkPath) {
        File canonicalCache = canonicalCacheDirectory(cacheDir);
        if (canonicalCache == null || apkPath == null || apkPath.isEmpty()) return false;
        File apk = validatedCachedApk(canonicalCache, new File(apkPath));
        return apk != null && apk.delete();
    }

    private static File canonicalCacheDirectory(File cacheDir) {
        if (cacheDir == null) return null;
        try {
            File canonical = cacheDir.getCanonicalFile();
            return canonical.isDirectory() ? canonical : null;
        } catch (IOException ignored) {
            return null;
        }
    }

    private static File validatedCachedApk(File canonicalCache, File candidate) {
        if (Files.isSymbolicLink(candidate.toPath())) return null;
        try {
            File canonical = candidate.getCanonicalFile();
            if (!canonicalCache.equals(canonical.getParentFile())
                    || !isUpdateApkName(candidate.getName())
                    || !isUpdateApkName(canonical.getName())
                    || !canonical.isFile()) {
                return null;
            }
            return canonical;
        } catch (IOException ignored) {
            return null;
        }
    }

    private static boolean isUpdateApkName(String name) {
        return name != null && UPDATE_APK_NAME.matcher(name).matches();
    }
}
