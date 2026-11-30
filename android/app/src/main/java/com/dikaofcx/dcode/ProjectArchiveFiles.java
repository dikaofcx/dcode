package com.dikaofcx.dcode;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.PosixFilePermission;
import java.util.Set;

/** File operations shared by the Project ZIP import/export flows. */
final class ProjectArchiveFiles {
    private ProjectArchiveFiles() {}

    static boolean isReservedProjectPath(String relative) {
        if (relative == null) return false;
        String path = relative.replace(File.separatorChar, '/');
        if (path.equals(".git") || path.startsWith(".git/")) return true;
        return path.equals(".dcode/sessions") || path.startsWith(".dcode/sessions/")
                || path.equals(".dcode/rewind") || path.startsWith(".dcode/rewind/")
                || path.equals(".dcode/processes") || path.startsWith(".dcode/processes/")
                || path.equals(".dcode/index.json");
    }

    static boolean isReservedProjectPath(File projectRoot, File candidate) throws IOException {
        java.nio.file.Path root = projectRoot.getCanonicalFile().toPath();
        java.nio.file.Path path = candidate.getCanonicalFile().toPath();
        if (!path.startsWith(root) || path.equals(root)) {
            throw new IOException("Project path is outside the import workspace.");
        }
        String relative = root.relativize(path).toString().replace(File.separatorChar, '/');
        return isReservedProjectPath(relative);
    }

    static File[] listChildren(File directory) throws IOException {
        File[] children = directory.listFiles();
        if (children == null) {
            throw new IOException("Could not read project directory: " + directory.getName());
        }
        return children;
    }

    static void copyFileAtomicallyPreservingMode(File source, File destination) throws IOException {
        File parent = destination.getParentFile();
        if (parent == null) throw new IOException("Destination has no parent directory.");
        if (!parent.exists() && !parent.mkdirs() && !parent.isDirectory()) {
            throw new IOException("Could not create project folder for " + destination.getName());
        }

        Set<PosixFilePermission> existingMode = null;
        boolean existingExecutable = destination.exists() && destination.canExecute();
        if (destination.exists()) {
            try {
                existingMode = Files.getPosixFilePermissions(destination.toPath());
            } catch (UnsupportedOperationException ignored) {
                // Fall back to preserving the executable bit on non-POSIX storage.
            }
        }

        File temporary = new File(parent, destination.getName() + ".dcode-import-" + System.nanoTime());
        if (!temporary.createNewFile()) throw new IOException("Could not reserve a temporary import file.");
        try {
            try (InputStream input = new BufferedInputStream(Files.newInputStream(source.toPath()));
                 FileOutputStream raw = new FileOutputStream(temporary);
                 BufferedOutputStream output = new BufferedOutputStream(raw)) {
                byte[] buffer = new byte[16 * 1024];
                int read;
                while ((read = input.read(buffer)) != -1) output.write(buffer, 0, read);
                output.flush();
                raw.getFD().sync();
            }

            if (existingMode != null) {
                Files.setPosixFilePermissions(temporary.toPath(), existingMode);
            } else if (existingExecutable && !temporary.setExecutable(true, false)) {
                throw new IOException("Could not preserve executable permission for " + destination.getName());
            }

            try {
                Files.move(temporary.toPath(), destination.toPath(),
                        StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            } catch (AtomicMoveNotSupportedException unsupported) {
                Files.move(temporary.toPath(), destination.toPath(), StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {
            if (temporary.exists()) temporary.delete();
        }
    }
}
