package com.dikaofcx.dcode;

import java.io.File;
import java.nio.file.Files;

public final class UpdateApkCacheTest {
    public static void main(String[] args) throws Exception {
        File root = new File(args[0]);
        if (!root.mkdir()) throw new AssertionError("could not create test root");
        File cache = new File(root, "cache");
        if (!cache.mkdir()) throw new AssertionError("could not create cache directory");

        File previous = write(cache, "dcode-beta-28.apk");
        File pending = write(cache, "dcode-beta-29.apk");
        File unrelated = write(cache, "notes.apk");
        File partial = write(cache, "dcode-beta-30-123-456-0.apk.part");
        File outside = write(root, "dcode-beta-27.apk");
        File symlink = new File(cache, "dcode-beta-26.apk");
        Files.createSymbolicLink(symlink.toPath(), outside.toPath());
        File nestedDirectory = new File(cache, "nested");
        if (!nestedDirectory.mkdir()) throw new AssertionError("could not create nested directory");
        File nested = write(nestedDirectory, "dcode-beta-25.apk");
        File matchingDirectory = new File(cache, "dcode-beta-24.apk");
        if (!matchingDirectory.mkdir()) throw new AssertionError("could not create named directory");

        check(UpdateApkCache.pruneUpdateApks(cache, outside.getAbsolutePath()) == 0,
                "an outside keep path must not authorize pruning");
        check(previous.isFile() && pending.isFile(), "invalid keep path must leave cached APKs alone");

        check(UpdateApkCache.pruneUpdateApks(cache, pending.getAbsolutePath()) == 1,
                "a new verified APK should prune the stale versioned APK");
        check(!previous.exists(), "the older versioned APK should be removed");
        check(pending.isFile(), "the pending APK must be retained for installation/retry");
        check(unrelated.isFile() && partial.isFile(), "unrelated and partial files must be preserved");
        check(symlink.exists() && outside.isFile(), "symlinks and their external targets must be preserved");
        check(nested.isFile() && matchingDirectory.isDirectory(),
                "nested files and directories named like APKs must be preserved");

        File concurrentPending = write(cache, "dcode-beta-30.apk");
        check(UpdateApkCache.deleteInstalledApk(cache, pending.getAbsolutePath()),
                "the APK confirmed installed should be deleted");
        check(!pending.exists(), "the installed APK should no longer consume cache space");
        check(concurrentPending.isFile(), "cleanup for one install must not delete another pending APK");
        check(!UpdateApkCache.deleteInstalledApk(cache, outside.getAbsolutePath()),
                "an APK outside the cache must not be deleted");
        check(!UpdateApkCache.deleteInstalledApk(cache, symlink.getAbsolutePath()),
                "a symlinked APK path must not be followed or deleted");
        check(symlink.exists() && outside.isFile(), "rejected cleanup paths must remain untouched");
        check(unrelated.isFile() && partial.isFile() && nested.isFile() && outside.isFile(),
                "cleanup must leave unrelated, partial, nested, and external files intact");
        System.out.println("UpdateApkCache tests passed.");
    }

    private static File write(File directory, String name) throws Exception {
        File file = new File(directory, name);
        Files.write(file.toPath(), new byte[] {1, 2, 3});
        return file;
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
