package com.dikaofcx.dcode;

import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;

public final class LocalProjectPathMapperTest {
    public static void main(String[] args) throws Exception {
        testMapsToTheSelectedDirectoryWithoutStaging();
        testMapsTheVolumeRoot();
        testRejectsMalformedAndEscapingIds();
        testRejectsProtectedDirectories();
        testRejectsSymlinks();
        System.out.println("LocalProjectPathMapper tests passed.");
    }

    private static void testMapsToTheSelectedDirectoryWithoutStaging() throws Exception {
        Path volume = Files.createTempDirectory("dcode-direct-project-");
        try {
            Path selected = Files.createDirectories(volume.resolve("Projects/sample"));
            Path appPrivate = Files.createDirectories(volume.resolve("app-private/workspace"));
            File mapped = LocalProjectPathMapper.map(volume.toFile(), "primary:Projects/sample");
            assertEquals(selected.toRealPath(), mapped.toPath());
            assertNotEquals(appPrivate.toRealPath(), mapped.toPath());

            Path probe = mapped.toPath().resolve("direct-path-probe.txt");
            Files.writeString(probe, "written at the selected Project root");
            assertEquals("written at the selected Project root", Files.readString(selected.resolve("direct-path-probe.txt")));
            assertTrue(Files.notExists(appPrivate.resolve("direct-path-probe.txt")), "must not write an app-private staging copy");
        } finally {
            deleteRecursively(volume);
        }
    }

    private static void testMapsTheVolumeRoot() throws Exception {
        Path volume = Files.createTempDirectory("dcode-volume-root-");
        try {
            assertEquals(volume.toRealPath(), LocalProjectPathMapper.map(volume.toFile(), "primary:").toPath());
            assertEquals("ABCD-1234", LocalProjectPathMapper.volumeId("ABCD-1234:Projects/demo"));
        } finally {
            deleteRecursively(volume);
        }
    }

    private static void testRejectsMalformedAndEscapingIds() throws Exception {
        Path volume = Files.createTempDirectory("dcode-invalid-project-");
        try {
            assertRejected(volume, null);
            assertRejected(volume, "");
            assertRejected(volume, "primary");
            assertRejected(volume, "../primary:Projects/demo");
            assertRejected(volume, "primary:/outside");
            assertRejected(volume, "primary:../outside");
            assertRejected(volume, "primary:sub/../../outside");
            assertRejected(volume, "primary:sub//file");
            assertRejected(volume, "primary:sub/");
            assertRejected(volume, "primary:sub:colon");
            assertRejected(volume, "bad/volume:Projects/demo");
            assertRejected(volume, "primary:.");
        } finally {
            deleteRecursively(volume);
        }
    }

    private static void testRejectsProtectedDirectories() throws Exception {
        Path volume = Files.createTempDirectory("dcode-protected-project-");
        try {
            assertRejected(volume, "primary:Android/data");
            assertRejected(volume, "primary:android/data/com.example");
            assertRejected(volume, "primary:Android/obb");
            assertRejected(volume, "primary:android/obb/package");
            assertNotNull(LocalProjectPathMapper.map(volume.toFile(), "primary:Android/media"));
        } finally {
            deleteRecursively(volume);
        }
    }

    private static void testRejectsSymlinks() throws Exception {
        Path volume = Files.createTempDirectory("dcode-symlink-project-");
        Path outside = Files.createTempDirectory("dcode-symlink-outside-");
        try {
            Path project = Files.createDirectories(volume.resolve("Projects/sample"));
            Files.createSymbolicLink(project.resolve("escape"), outside);
            assertRejected(volume, "primary:Projects/sample/escape");
        } finally {
            deleteRecursively(volume);
            deleteRecursively(outside);
        }
    }

    private static void assertRejected(Path volume, String documentId) throws Exception {
        File mapped = LocalProjectPathMapper.map(volume.toFile(), documentId);
        if (mapped != null) throw new AssertionError("expected unsafe document ID to be rejected: " + documentId);
    }

    private static void assertTrue(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static void assertNotEquals(Object unexpected, Object actual) {
        if (unexpected.equals(actual)) throw new AssertionError("unexpected equal values: " + actual);
    }

    private static void assertEquals(Object expected, Object actual) {
        if (!expected.equals(actual)) throw new AssertionError("expected " + expected + " but got " + actual);
    }

    private static void assertNotNull(Object value) {
        if (value == null) throw new AssertionError("expected a supported path");
    }

    private static void deleteRecursively(Path path) throws Exception {
        if (Files.notExists(path)) return;
        try (java.util.stream.Stream<Path> paths = Files.walk(path)) {
            for (Path entry : paths.sorted(java.util.Comparator.reverseOrder()).toList()) Files.deleteIfExists(entry);
        }
    }
}
