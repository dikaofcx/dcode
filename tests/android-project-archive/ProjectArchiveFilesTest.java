package com.dikaofcx.dcode;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.attribute.PosixFilePermission;
import java.nio.file.attribute.PosixFilePermissions;
import java.util.Set;

public final class ProjectArchiveFilesTest {
    public static void main(String[] args) throws Exception {
        reservedProjectDataIsExcludedFromArchives();
        fullWorkspaceImportProtectsReservedState();
        unreadableDirectoryFailsInsteadOfSilentlyOmittingFiles();
        replacingAnExecutableFilePreservesItsMode();
        System.out.println("ProjectArchiveFiles tests passed.");
    }

    private static void reservedProjectDataIsExcludedFromArchives() {
        check(ProjectArchiveFiles.isReservedProjectPath(".dcode/sessions"), "session folder must be reserved");
        check(ProjectArchiveFiles.isReservedProjectPath(".dcode/sessions/session-1.json"),
                "saved session records must be reserved");
        check(ProjectArchiveFiles.isReservedProjectPath(".dcode/rewind/state.json"), "rewind data must be reserved");
        check(ProjectArchiveFiles.isReservedProjectPath(".dcode/processes/job.log"), "process logs must be reserved");
        check(ProjectArchiveFiles.isReservedProjectPath(".dcode/index.json"), "generated index must be reserved");
        check(ProjectArchiveFiles.isReservedProjectPath(".git/config"), "Git metadata must be reserved");
        check(!ProjectArchiveFiles.isReservedProjectPath(".dcode/memory.md"),
                "ordinary project memory should remain importable/exportable");
        check(!ProjectArchiveFiles.isReservedProjectPath(".dcode/sessions-old/note.json"),
                "similarly named user paths must not be excluded");
    }

    private static void unreadableDirectoryFailsInsteadOfSilentlyOmittingFiles() {
        File unreadable = new File("unreadable-project-folder") {
            @Override
            public File[] listFiles() {
                return null;
            }
        };
        try {
            ProjectArchiveFiles.listChildren(unreadable);
            throw new AssertionError("unreadable folder must fail export");
        } catch (IOException expected) {
            check(expected.getMessage().contains("Could not read project directory"),
                    "failure should identify the unreadable directory");
        }
    }

    private static void fullWorkspaceImportProtectsReservedState() throws Exception {
        File root = Files.createTempDirectory("dcode-full-import-").toFile();
        try {
            check(ProjectArchiveFiles.isReservedProjectPath(root,
                            new File(root, "./.dcode/sessions/saved.json")),
                    "full-workspace import must skip normalized saved-session entries");
            check(ProjectArchiveFiles.isReservedProjectPath(root,
                            new File(root, ".git/config")),
                    "full-workspace import must skip Git metadata");
            check(!ProjectArchiveFiles.isReservedProjectPath(root,
                            new File(root, ".dcode/memory.md")),
                    "ordinary project memory should still be importable");
            try {
                ProjectArchiveFiles.isReservedProjectPath(root,
                        new File(root.getParentFile(), "outside.json"));
                throw new AssertionError("outside paths must be rejected");
            } catch (IOException expected) {
                check(expected.getMessage().contains("outside"),
                        "outside-path rejection should be explicit");
            }
        } finally {
            Files.deleteIfExists(root.toPath());
        }
    }

    private static void replacingAnExecutableFilePreservesItsMode() throws Exception {
        if (File.separatorChar == '\\') return;
        File directory = Files.createTempDirectory("dcode-project-archive-").toFile();
        File source = new File(directory, "staged-tool");
        File destination = new File(directory, "project-tool");
        try {
            Files.writeString(source.toPath(), "new content");
            Files.writeString(destination.toPath(), "old content");
            Set<PosixFilePermission> expected = PosixFilePermissions.fromString("rwxr-x---");
            Files.setPosixFilePermissions(destination.toPath(), expected);

            ProjectArchiveFiles.copyFileAtomicallyPreservingMode(source, destination);

            check(Files.readString(destination.toPath()).equals("new content"),
                    "replacement should contain the imported bytes");
            check(Files.getPosixFilePermissions(destination.toPath()).equals(expected),
                    "replacement should retain the existing executable and access mode");
        } finally {
            Files.deleteIfExists(source.toPath());
            Files.deleteIfExists(destination.toPath());
            Files.deleteIfExists(directory.toPath());
        }
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
