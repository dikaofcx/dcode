package com.dikaofcx.dcode;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import android.speech.tts.Voice;

import java.util.Locale;
import java.util.Set;

/**
 * Explicit, one-utterance voice helper. It never uses the network SpeechRecognizer:
 * recognition is enabled only through Android's on-device recognizer on API 31+.
 * TTS is selected only when Android reports a voice that does not require network.
 */
public final class LocalVoiceChat implements AutoCloseable {
    public interface Listener {
        void onStatus(String status);
        void onTranscript(String text);
    }

    private final Activity activity;
    private final Listener listener;
    private SpeechRecognizer recognizer;
    private TextToSpeech tts;
    private Voice offlineVoice;
    private boolean ttsReady;
    private String pendingSpeech;

    public LocalVoiceChat(Activity activity, Listener listener) {
        this.activity = activity;
        this.listener = listener;
    }

    public static boolean isOfflineRecognitionAvailable(Context context) {
        return Build.VERSION.SDK_INT >= 31
                && SpeechRecognizer.isOnDeviceRecognitionAvailable(context);
    }

    /** Initializes only the local TTS capability; it does not access the microphone. */
    public void prepare() {
        if (tts != null) return;
        tts = new TextToSpeech(activity, status -> {
            if (status != TextToSpeech.SUCCESS || tts == null) {
                listener.onStatus("Local speech output is unavailable; replies will stay on screen.");
                return;
            }
            ttsReady = true;
            Set<Voice> voices = tts.getVoices();
            if (voices != null) {
                String preferredLanguage = Locale.getDefault().getLanguage();
                for (Voice candidate : voices) {
                    if (!candidate.isNetworkConnectionRequired()
                            && candidate.getLocale() != null
                            && candidate.getLocale().getLanguage().equalsIgnoreCase(preferredLanguage)) {
                        offlineVoice = candidate;
                        break;
                    }
                }
                if (offlineVoice == null) {
                    for (Voice candidate : voices) {
                        if (!candidate.isNetworkConnectionRequired()) {
                            offlineVoice = candidate;
                            break;
                        }
                    }
                }
            }
            if (offlineVoice != null) {
                tts.setVoice(offlineVoice);
                listener.onStatus("Offline voice ready. Tap the phone button to speak; the microphone is otherwise off.");
                if (pendingSpeech != null) {
                    String text = pendingSpeech;
                    pendingSpeech = null;
                    speak(text);
                }
            } else {
                listener.onStatus("No offline voice is installed. Replies will stay on screen; no network voice is used.");
            }
        });
    }

    /** Starts one explicit recognition turn using the device-local recognizer. */
    public void listenOnce() {
        if (Build.VERSION.SDK_INT < 31) {
            listener.onStatus("On-device speech recognition requires Android 12 or later.");
            return;
        }
        if (!isOfflineRecognitionAvailable(activity)) {
            listener.onStatus("On-device speech recognition is unavailable on this device.");
            return;
        }
        stopRecognizer();
        try {
            recognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(activity);
            recognizer.setRecognitionListener(new RecognitionListener() {
                @Override public void onReadyForSpeech(Bundle params) {
                    listener.onStatus("Listening now · on-device · tap End to stop.");
                }
                @Override public void onBeginningOfSpeech() { }
                @Override public void onRmsChanged(float rmsdB) { }
                @Override public void onBufferReceived(byte[] buffer) { }
                @Override public void onEndOfSpeech() {
                    listener.onStatus("Transcribing on this device…");
                }
                @Override public void onError(int error) {
                    releaseRecognizer(false);
                    listener.onStatus("Offline recognition failed (code " + error + "). Tap to try again; no online fallback was used.");
                }
                @Override public void onResults(Bundle results) {
                    String text = "";
                    if (results != null) {
                        java.util.ArrayList<String> choices = results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
                        if (choices != null && !choices.isEmpty()) text = choices.get(0);
                    }
                    releaseRecognizer(false);
                    if (text.trim().isEmpty()) listener.onStatus("No speech was recognized. Tap to try again.");
                    else listener.onTranscript(text.trim());
                }
                @Override public void onPartialResults(Bundle partialResults) { }
                @Override public void onEvent(int eventType, Bundle params) { }
            });
            Intent request = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag());
            request.putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
            request.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, false);
            recognizer.startListening(request);
            listener.onStatus("Starting on-device recognizer…");
        } catch (Throwable error) {
            stopRecognizer();
            listener.onStatus("Could not start the on-device recognizer: " + error.getMessage());
        }
    }

    public void speak(String text) {
        if (text == null || text.trim().isEmpty()) return;
        if (!ttsReady) {
            pendingSpeech = text;
            listener.onStatus("Preparing offline voice…");
            return;
        }
        if (offlineVoice == null || tts == null) {
            listener.onStatus("No offline voice is installed. Reply is available as text only.");
            return;
        }
        String spoken = text.length() > 2400 ? text.substring(0, 2390) + "…" : text;
        tts.speak(spoken, TextToSpeech.QUEUE_FLUSH, null, "dcode-reply");
        listener.onStatus("Speaking with the installed offline voice. Microphone is off.");
    }

    public void stopListening() {
        stopRecognizer();
    }

    private void stopRecognizer() {
        releaseRecognizer(true);
    }

    private void releaseRecognizer(boolean cancel) {
        if (recognizer != null) {
            if (cancel) try { recognizer.cancel(); } catch (Throwable ignored) { }
            try { recognizer.destroy(); } catch (Throwable ignored) { }
            recognizer = null;
        }
    }

    @Override
    public void close() {
        stopRecognizer();
        if (tts != null) {
            try { tts.stop(); } catch (Throwable ignored) { }
            try { tts.shutdown(); } catch (Throwable ignored) { }
            tts = null;
        }
        pendingSpeech = null;
        ttsReady = false;
        offlineVoice = null;
    }
}
