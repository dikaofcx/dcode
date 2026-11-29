package com.dikaofcx.dcode;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;

public final class UpdateProgressFileTest {
    public static void main(String[] args) throws Exception {
        File cache = new File(args[0]);
        if (!cache.mkdir()) throw new AssertionError("could not create cache fixture");

        File staleSameProcess = part(cache, "dcode-beta-17-123-100000000000-0.apk.part", 10_000L);
        File staleOtherProcess = part(cache, "dcode-beta-17-999-200000000000-0.apk.part", 30_000L);
        File staleOtherVersion = part(cache, "dcode-beta-18-123-300000000000-0.apk.part", 30_000L);
        File current = part(cache, "dcode-beta-17-123-400000000000-0.apk.part", 30_000L);
        File latest = part(cache, "dcode-beta-17-123-500000000000-1.apk.part", 40_000L);

        check(latest.equals(UpdateProgressFile.findCurrentPartial(cache, 17, 123, 20_000L)),
                "progress should select the newest current-process file for this version");
        check(UpdateProgressFile.findCurrentPartial(cache, 17, 123, 50_000L) == null,
                "a stale part created before this download attempt must be ignored");
        check(staleOtherVersion.equals(UpdateProgressFile.findCurrentPartial(cache, 18, 123, 20_000L)),
                "the selected version must match the update manifest");
        check(staleOtherProcess.equals(UpdateProgressFile.findCurrentPartial(cache, 17, 999, 20_000L)),
                "the selected process must match the active native updater");
        check(UpdateProgressFile.findCurrentPartial(null, 17, 123, 0L) == null,
                "a missing cache directory must be handled safely");
        check(staleSameProcess.isFile() && staleOtherProcess.isFile() && staleOtherVersion.isFile()
                        && current.isFile() && latest.isFile(),
                "test fixtures must remain in the cache directory");
        System.out.println("UpdateProgressFile tests passed.");
    }

    private static File part(File cache, String name, long modifiedAt) throws IOException {
        File file = new File(cache, name);
        try (FileOutputStream output = new FileOutputStream(file)) {
            output.write(new byte[] {1, 2, 3});
        }
        if (!file.setLastModified(modifiedAt)) {
            throw new AssertionError("could not set fixture modification time");
        }
        return file;
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
