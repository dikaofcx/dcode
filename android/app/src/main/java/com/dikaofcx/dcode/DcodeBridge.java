package com.dikaofcx.dcode;

public final class DcodeBridge {
    public static final int VOICE_EVENT_START = 1;
    public static final int VOICE_EVENT_LISTEN = 2;
    public static final int VOICE_EVENT_THINK = 3;
    public static final int VOICE_EVENT_SPEAK = 4;
    public static final int VOICE_EVENT_MUTE = 5;
    public static final int VOICE_EVENT_UNMUTE = 6;
    public static final int VOICE_EVENT_END = 7;
    public static final int VOICE_EVENT_READY = 8;
    public static final int VOICE_EVENT_RETRY = 9;

    static {
        System.loadLibrary("dcode_android");
    }

    private DcodeBridge() {}

    public static native long nativeCreateSession(
            String workspace,
            String model,
            String baseUrl,
            String apiKey,
            String protocol,
            String visionModel,
            MainActivity activity);

    public static native String nativeSaveProjectProviderSettings(
            String workspace, String model, String baseUrl, String protocol, String visionModel);

    public static native String nativeLoadProjectProviderSettings(String workspace);

    public static native String nativePrompt(long sessionId, String prompt, MainActivity activity);

    public static native void nativeCloseSession(long sessionId);

    public static native int nativeVoiceCallTransition(int event);

    public static native long nativeVoiceCallNoMatchRetryDelayMs();

    public static native String nativeResumeSession(long sessionId, String savedSessionId);

    public static native String nativeListSessions(String workspace);

    public static native String nativeSearchProject(String workspace, String query, int limit);

    public static native String nativeRenameSavedSession(long sessionId, String workspace, String oldId, String newId);

    public static native String nativeDeleteSavedSession(String workspace, String savedId);

    public static native String nativeStartServer(String workspace, int requestedPort, String password);

    public static native void nativeStopServer();

    public static native String nativeServerStatus();

    public static native String nativeServerLogs();

    public static native String nativeSetServerPassword(String password);

    public static native String nativeStartTunnel();

    public static native void nativeStopTunnel();

    public static native String nativeCreatePairingCode(String password);

    public static native String nativeCheckUpdate(int installedVersionCode, int apiLevel);

    public static native String nativeDownloadUpdate(String manifestJson, String cacheDir);
}
