package com.dikaofcx.dcode;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import android.util.Base64;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InputStream;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Runs one approved foreground shell command in Termux and returns its captured result. */
public final class TermuxCommandBridge {
    static final String RESULT_ACTION = "com.dikaofcx.dcode.TERMUX_COMMAND_RESULT";
    static final String RESULT_BUNDLE = "result";
    private static final String TERMUX_PACKAGE = "com.termux";
    private static final String RUN_COMMAND_ACTION = "com.termux.RUN_COMMAND";
    private static final String RUN_COMMAND_SERVICE = "com.termux.app.RunCommandService";
    private static final String TERMUX_BASH = "/data/data/com.termux/files/usr/bin/bash";
    private static final String TERMUX_PYTHON = "/data/data/com.termux/files/usr/bin/python";
    private static final String TERMUX_TIMEOUT = "/data/data/com.termux/files/usr/bin/timeout";
    private static final String TERMUX_BROKER = "/data/data/com.termux/files/home/.local/share/dcode/dcode_termux_broker.py";
    private static final String RUN_COMMAND_STDIN = "com.termux.RUN_COMMAND_STDIN";
    private static final AtomicInteger NEXT_ID = new AtomicInteger(1);
    private static final ConcurrentHashMap<Integer, PendingResult> PENDING = new ConcurrentHashMap<>();

    private TermuxCommandBridge() { }

    public static String run(Context context, String command, String workingDirectory, long timeoutMillis) {
        try {
            return runChecked(context, command, workingDirectory, timeoutMillis).toString();
        } catch (Exception error) {
            return result(-1, "", error.getMessage() == null ? error.getClass().getSimpleName() : error.getMessage()).toString();
        }
    }

    public static String startBroker(Context context, int port, String token, String workingDirectory) {
        try {
            if (port < 1 || port > 65535) throw new IllegalArgumentException("Invalid broker port.");
            if (token == null || !token.matches("[0-9a-f]{64}")) throw new IllegalArgumentException("Invalid one-time broker credential.");
            if (workingDirectory == null || !new File(workingDirectory).isDirectory()) {
                throw new IllegalArgumentException("The selected project working directory is not accessible to Dcode.");
            }

            String preflight = "test -x " + shellQuote(TERMUX_PYTHON)
                    + " && test -r " + shellQuote(workingDirectory)
                    + " && test -w " + shellQuote(workingDirectory)
                    + " && test -x " + shellQuote(workingDirectory);
            JSONObject ready = runChecked(context, preflight, workingDirectory, 15_000L);
            if (ready.optInt("exit_code", -1) != 0) {
                throw new IllegalStateException("Termux needs Python (`pkg install python`) and read/write access to the selected Project folder (run `termux-setup-storage` and grant storage access).");
            }

            byte[] source;
            try (InputStream input = context.getAssets().open("dcode_termux_broker.py");
                 ByteArrayOutputStream output = new ByteArrayOutputStream()) {
                byte[] buffer = new byte[8192];
                int count;
                while ((count = input.read(buffer)) != -1) output.write(buffer, 0, count);
                source = output.toByteArray();
            }
            String encoded = Base64.encodeToString(source, Base64.NO_WRAP);
            String brokerPath = shellQuote(TERMUX_BROKER);
            String installer = "mkdir -p \"$HOME/.local/share/dcode\" && printf '%s' "
                    + shellQuote(encoded)
                    + " | base64 -d > " + brokerPath + " && chmod 700 " + brokerPath;
            JSONObject installed = runChecked(context, installer, workingDirectory, 30_000L);
            if (installed.optInt("exit_code", -1) != 0) {
                String detail = installed.optString("stderr", "");
                throw new IllegalStateException("Could not install the Termux helper. Check Termux storage access and run `pkg install python`. " + detail);
            }

            JSONObject startup = new JSONObject();
            startup.put("host", "127.0.0.1");
            startup.put("port", port);
            startup.put("token", token);
            startup.put("workspace", workingDirectory);
            Intent run = new Intent(RUN_COMMAND_ACTION);
            run.setClassName(TERMUX_PACKAGE, RUN_COMMAND_SERVICE);
            run.putExtra("com.termux.RUN_COMMAND_PATH", TERMUX_PYTHON);
            run.putExtra("com.termux.RUN_COMMAND_ARGUMENTS", new String[]{TERMUX_BROKER});
            run.putExtra("com.termux.RUN_COMMAND_WORKDIR", workingDirectory);
            run.putExtra(RUN_COMMAND_STDIN, startup.toString() + "\n");
            run.putExtra("com.termux.RUN_COMMAND_BACKGROUND", true);
            run.putExtra("com.termux.RUN_COMMAND_LABEL", "Dcode local process helper");
            run.putExtra("com.termux.RUN_COMMAND_DESCRIPTION", "Starts Dcode's authenticated local helper for approved Project processes, LSP, and MCP.");
            context.startService(run);
            JSONObject response = result(0, "", "");
            response.put("ok", true);
            return response.toString();
        } catch (Exception error) {
            JSONObject response = result(-1, "", error.getMessage() == null ? error.getClass().getSimpleName() : error.getMessage());
            try { response.put("ok", false); } catch (Exception ignored) { }
            return response.toString();
        }
    }

    private static JSONObject runChecked(Context context, String command, String workingDirectory, long timeoutMillis) throws Exception {
        if (command == null || command.trim().isEmpty()) throw new IllegalArgumentException("Shell command is empty.");
        if (workingDirectory == null || !new File(workingDirectory).isDirectory()) {
            throw new IllegalArgumentException("The selected project working directory is not accessible to Termux.");
        }
        try {
            context.getPackageManager().getPackageInfo(TERMUX_PACKAGE, 0);
        } catch (PackageManager.NameNotFoundException missing) {
            throw new IllegalStateException("Install the official Termux app (package com.termux) and complete Termux shell setup.");
        }
        if (Build.VERSION.SDK_INT >= 23
                && context.checkSelfPermission("com.termux.permission.RUN_COMMAND") != PackageManager.PERMISSION_GRANTED) {
            throw new SecurityException("Allow Dcode to run commands in Termux from Dcode App info → Permissions → Additional permissions.");
        }

        int id = NEXT_ID.getAndIncrement();
        PendingResult pending = new PendingResult();
        PENDING.put(id, pending);
        Intent callback = new Intent(context, TermuxCommandResultReceiver.class)
                .setAction(RESULT_ACTION)
                .putExtra("execution_id", id);
        int pendingFlags = PendingIntent.FLAG_ONE_SHOT;
        if (Build.VERSION.SDK_INT >= 31) pendingFlags |= PendingIntent.FLAG_MUTABLE;
        PendingIntent resultIntent = PendingIntent.getBroadcast(context, id, callback, pendingFlags);

        long boundedTimeout = Math.max(1000L, Math.min(timeoutMillis, 30L * 60L * 1000L));
        long seconds = Math.max(1L, (boundedTimeout + 999L) / 1000L);
        String wrapped = TERMUX_TIMEOUT + " --signal=TERM --kill-after=5s " + seconds + "s "
                + TERMUX_BASH + " -c " + shellQuote(command);
        Intent run = new Intent(RUN_COMMAND_ACTION);
        run.setClassName(TERMUX_PACKAGE, RUN_COMMAND_SERVICE);
        run.putExtra("com.termux.RUN_COMMAND_PATH", TERMUX_BASH);
        run.putExtra("com.termux.RUN_COMMAND_ARGUMENTS", new String[]{"-c", wrapped});
        run.putExtra("com.termux.RUN_COMMAND_WORKDIR", workingDirectory);
        run.putExtra("com.termux.RUN_COMMAND_BACKGROUND", true);
        run.putExtra("com.termux.RUN_COMMAND_LABEL", "Dcode project command");
        run.putExtra("com.termux.RUN_COMMAND_DESCRIPTION", "Runs a command approved in Dcode with the selected project as its working directory.");
        run.putExtra("com.termux.RUN_COMMAND_PENDING_INTENT", resultIntent);

        try {
            context.startService(run);
        } catch (Exception error) {
            PENDING.remove(id);
            resultIntent.cancel();
            throw new IllegalStateException("Termux could not start the command. Check RUN_COMMAND permission and allow-external-apps in Termux settings.", error);
        }

        boolean completed;
        try {
            completed = pending.latch.await(boundedTimeout + 15_000L, TimeUnit.MILLISECONDS);
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            PENDING.remove(id);
            throw new IllegalStateException("Interrupted while waiting for Termux.", interrupted);
        }
        PENDING.remove(id);
        resultIntent.cancel();
        if (!completed) return result(124, "", "Termux command exceeded its time limit.");
        return pending.result == null ? result(-1, "", "Termux returned no command result.") : pending.result;
    }

    static void deliver(Intent intent) {
        if (intent == null) return;
        int id = intent.getIntExtra("execution_id", -1);
        PendingResult pending = PENDING.get(id);
        if (pending == null) return;
        try {
            Bundle bundle = intent.getBundleExtra(RESULT_BUNDLE);
            if (bundle == null) {
                pending.result = result(-1, "", "Termux returned no result bundle. Check allow-external-apps and update Termux.");
            } else {
                int internalError = bundle.getInt("err", -1);
                String internalMessage = bundle.getString("errmsg", "");
                if (internalError != -1) {
                    pending.result = result(-1, "", "Termux error: " + (internalMessage == null || internalMessage.isEmpty() ? "command service failed" : internalMessage));
                } else {
                    int exitCode = bundle.getInt("exitCode", -1);
                    String stdout = bundle.getString("stdout", "");
                    String stderr = bundle.getString("stderr", "");
                    pending.result = result(exitCode, stdout == null ? "" : stdout, stderr == null ? "" : stderr);
                }
            }
        } catch (Exception error) {
            pending.result = result(-1, "", "Could not read Termux command result: " + error.getMessage());
        } finally {
            pending.latch.countDown();
        }
    }

    private static JSONObject result(int exitCode, String stdout, String stderr) {
        JSONObject value = new JSONObject();
        try {
            value.put("exit_code", exitCode);
            value.put("stdout", stdout == null ? "" : stdout);
            value.put("stderr", stderr == null ? "" : stderr);
        } catch (Exception ignored) { }
        return value;
    }

    private static String shellQuote(String value) {
        return "'" + value.replace("'", "'\\''") + "'";
    }

    private static final class PendingResult {
        final CountDownLatch latch = new CountDownLatch(1);
        volatile JSONObject result;
    }
}
