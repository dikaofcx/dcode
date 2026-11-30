package com.dikaofcx.dcode;

import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;

import java.io.IOException;

/** Persists and releases the SAF grant for the user's selected Project folder. */
public final class ProjectWorkspaceManager {
    private final ContentResolver resolver;

    public ProjectWorkspaceManager(Context context) {
        this.resolver = context.getApplicationContext().getContentResolver();
    }

    /** Persist read/write tree permission for an ACTION_OPEN_DOCUMENT_TREE result. */
    public void persistTreePermission(Uri treeUri, int resultFlags) throws IOException {
        if (treeUri == null) throw new IOException("No tree URI was provided.");
        int flags = resultFlags & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        int required = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
        if ((flags & required) != required) throw new IOException("Tree must grant both read and write permission.");
        try {
            resolver.takePersistableUriPermission(treeUri, required);
        } catch (SecurityException e) {
            throw new IOException("Could not persist read/write tree permission.", e);
        }
    }

    /** True only when the exact tree URI still has both persisted capabilities. */
    public boolean hasReadWriteTreePermission(Uri treeUri) {
        if (treeUri == null) return false;
        for (android.content.UriPermission permission : resolver.getPersistedUriPermissions()) {
            if (treeUri.equals(permission.getUri())
                    && permission.isReadPermission() && permission.isWritePermission()) return true;
        }
        return false;
    }

    /** Release a tree grant that is no longer the active Project folder. */
    public void releaseTreePermission(Uri treeUri) {
        if (treeUri == null) return;
        int flags = 0;
        for (android.content.UriPermission permission : resolver.getPersistedUriPermissions()) {
            if (treeUri.equals(permission.getUri())) {
                if (permission.isReadPermission()) flags |= Intent.FLAG_GRANT_READ_URI_PERMISSION;
                if (permission.isWritePermission()) flags |= Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
                break;
            }
        }
        if (flags == 0) return;
        try {
            resolver.releasePersistableUriPermission(treeUri, flags);
        } catch (SecurityException ignored) {
            // The grant may already have been revoked by the storage provider.
        }
    }
}
