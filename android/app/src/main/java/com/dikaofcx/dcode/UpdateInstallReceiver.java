package com.dikaofcx.dcode;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.widget.Toast;

/** Receives the Android package installer result; installation is never silent. */
public final class UpdateInstallReceiver extends BroadcastReceiver {
    public static final String ACTION_INSTALL_STATUS = "com.dikaofcx.dcode.UPDATE_INSTALL_STATUS";
    public static final String EXTRA_APK_PATH = "com.dikaofcx.dcode.UPDATE_APK_PATH";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null || !ACTION_INSTALL_STATUS.equals(intent.getAction())) return;
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirmation = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            if (confirmation != null) {
                confirmation.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                context.startActivity(confirmation);
            } else {
                Toast.makeText(context, "Android did not provide an install confirmation screen.", Toast.LENGTH_LONG).show();
            }
        } else if (status == PackageInstaller.STATUS_SUCCESS) {
            String apkPath = intent.getStringExtra(EXTRA_APK_PATH);
            UpdateApkCache.deleteInstalledApk(context.getCacheDir(), apkPath);
            MainActivity.clearCompletedUpdatePreferences(context, apkPath);
            Toast.makeText(context, "Dcode update installed.", Toast.LENGTH_LONG).show();
        } else {
            String message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
            Toast.makeText(context, "Dcode update was not installed" + (message == null ? "." : ": " + message), Toast.LENGTH_LONG).show();
        }
    }
}
