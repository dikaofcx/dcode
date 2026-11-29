package com.dikaofcx.dcode;

import java.io.File;

/** Finds the unique temporary APK created by the current native updater attempt. */
public final class UpdateProgressFile {
    private static final String PART_SUFFIX = ".apk.part";

    private UpdateProgressFile() {}

    public static File findCurrentPartial(
            File cacheDir, int versionCode, int processId, long downloadStartedAtMillis) {
        if (cacheDir == null || !cacheDir.isDirectory() || versionCode <= 0 || processId <= 0) {
            return null;
        }

        String prefix = "dcode-beta-" + versionCode + "-" + processId + "-";
        File[] candidates = cacheDir.listFiles();
        if (candidates == null) return null;

        File latest = null;
        for (File candidate : candidates) {
            String name = candidate.getName();
            if (!candidate.isFile()
                    || !name.startsWith(prefix)
                    || !name.endsWith(PART_SUFFIX)
                    || candidate.lastModified() < downloadStartedAtMillis) {
                continue;
            }
            if (latest == null
                    || candidate.lastModified() > latest.lastModified()
                    || (candidate.lastModified() == latest.lastModified()
                            && name.compareTo(latest.getName()) > 0)) {
                latest = candidate;
            }
        }
        return latest;
    }
}
