package com.dikaofcx.dcode;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** Receives only the explicit PendingIntent created by TermuxCommandBridge. */
public final class TermuxCommandResultReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        TermuxCommandBridge.deliver(intent);
    }
}
