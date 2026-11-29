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
import android.speech.tts.UtteranceProgressListener;
import android.speech.tts.Voice;

import java.util.Locale;
import java.util.Set;

/**
 * Explicit on-device speech bridge. Recognition is created only after an explicit call action,
 * and only through Android's on-device recognizer. TTS uses only an installed offline voice.
 */
public final class LocalVoiceChat implements AutoCloseable {
    public interface Listener {
        void onStatus(String status);
        void onAudioLevel(float rmsdB);
        void onTranscript(String text);
        void onRecognitionError(int error);
        void onSpeechCompleted();
    }

    private static final class RecognitionTurn {
        final SpeechRecognizer recognizer;
        boolean finished;

        RecognitionTurn(SpeechRecognizer recognizer) {
            this.recognizer = recognizer;
        }
    }

    private final Activity activity;
    private final Listener listener;
    private RecognitionTurn activeTurn;
    private TextToSpeech tts;
    private Voice offlineVoice;
    private boolean ttsReady;
    private volatile boolean speaking;
    private volatile boolean closed;
    private String pendingSpeech;
    private volatile String activeUtteranceId;
    private long speechGeneration;

    public LocalVoiceChat(Activity activity, Listener listener) {
        this.activity = activity;
        this.listener = listener;
    }

    public static boolean isOfflineRecognitionAvailable(Context context) {
        return Build.VERSION.SDK_INT >= 31
                && SpeechRecognizer.isOnDeviceRecognitionAvailable(context);
    }

    /** Initializes only local TTS capability; it does not access the microphone. */
    public void prepare() {
        if (tts != null || closed) return;
        tts = new TextToSpeech(activity, status -> {
            if (closed || tts == null) return;
            if (status != TextToSpeech.SUCCESS) {
                ttsReady = true;
                listener.onStatus("Offline speech output could not be initialized. Replies will stay on screen.");
                completePendingWithoutAudio();
                return;
            }

            ttsReady = true;
            tts.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                @Override public void onStart(String utteranceId) {
                    activity.runOnUiThread(() -> {
                        if (closed || !isCurrentUtterance(utteranceId)) return;
                        speaking = true;
                        listener.onStatus("Speaking with the installed offline voice. Microphone is off.");
                    });
                }

                @Override public void onDone(String utteranceId) {
                    finishSpeechTurn(utteranceId);
                }

                @Override public void onError(String utteranceId) {
                    if (isCurrentUtterance(utteranceId)) {
                        listener.onStatus("Offline speech output failed. The reply remains available as text.");
                    }
                    finishSpeechTurn(utteranceId);
                }

                @Override public void onStop(String utteranceId, boolean interrupted) {
                    finishSpeechTurn(utteranceId);
                }
            });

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
                if (tts.setVoice(offlineVoice) != TextToSpeech.SUCCESS) {
                    offlineVoice = null;
                }
            }

            if (offlineVoice != null) {
                listener.onStatus("Offline voice output is ready.");
                if (pendingSpeech != null) {
                    String text = pendingSpeech;
                    pendingSpeech = null;
                    speak(text);
                }
            } else {
                listener.onStatus("No offline voice is installed. Replies will stay on screen; no network voice is used.");
                completePendingWithoutAudio();
            }
        });
    }

    /** Starts one explicit recognition turn using the device-local recognizer. */
    public void listenOnce() {
        if (closed) return;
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
            SpeechRecognizer created = SpeechRecognizer.createOnDeviceSpeechRecognizer(activity);
            RecognitionTurn turn = new RecognitionTurn(created);
            activeTurn = turn;
            created.setRecognitionListener(new RecognitionListener() {
                @Override public void onReadyForSpeech(Bundle params) {
                    if (isCurrentTurn(turn)) listener.onStatus("Listening now · on-device · tap Mute to pause.");
                }
                @Override public void onBeginningOfSpeech() { }
                @Override public void onRmsChanged(float rmsdB) {
                    if (isCurrentTurn(turn)) listener.onAudioLevel(rmsdB);
                }
                @Override public void onBufferReceived(byte[] buffer) { }
                @Override public void onEndOfSpeech() {
                    if (isCurrentTurn(turn)) listener.onStatus("Finishing on-device transcription… Microphone is off.");
                }
                @Override public void onError(int error) {
                    if (!finishRecognitionTurn(turn, false)) return;
                    if (!closed) listener.onRecognitionError(error);
                }
                @Override public void onResults(Bundle results) {
                    String text = "";
                    if (results != null) {
                        java.util.ArrayList<String> choices = results.getStringArrayList(
                                SpeechRecognizer.RESULTS_RECOGNITION);
                        if (choices != null && !choices.isEmpty()) text = choices.get(0);
                    }
                    if (!finishRecognitionTurn(turn, false) || closed) return;
                    String transcript = text.trim();
                    if (transcript.isEmpty()) listener.onRecognitionError(SpeechRecognizer.ERROR_NO_MATCH);
                    else listener.onTranscript(transcript);
                }
                @Override public void onPartialResults(Bundle partialResults) { }
                @Override public void onEvent(int eventType, Bundle params) { }
            });
            Intent request = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM);
            request.putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag());
            request.putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true);
            request.putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, false);
            created.startListening(request);
            listener.onStatus("Starting on-device recognizer…");
        } catch (Throwable error) {
            stopRecognizer();
            String message = error.getMessage();
            listener.onStatus("Could not start the on-device recognizer" +
                    (message == null || message.trim().isEmpty() ? "." : ": " + message));
        }
    }

    public void speak(String text) {
        if (closed || text == null || text.trim().isEmpty()) return;
        if (!ttsReady) {
            pendingSpeech = text;
            listener.onStatus("Preparing offline voice…");
            return;
        }
        if (offlineVoice == null || tts == null) {
            pendingSpeech = null;
            activeUtteranceId = null;
            speaking = false;
            listener.onStatus("No offline voice is installed. Reply is available as text only; no network voice is used.");
            listener.onSpeechCompleted();
            return;
        }

        String spoken = text.length() > 2400 ? text.substring(0, 2390) + "…" : text;
        String utteranceId = "dcode-reply-" + (++speechGeneration);
        activeUtteranceId = utteranceId;
        int result = tts.speak(spoken, TextToSpeech.QUEUE_FLUSH, null, utteranceId);
        if (result == TextToSpeech.ERROR && isCurrentUtterance(utteranceId)) {
            activeUtteranceId = null;
            speaking = false;
            listener.onStatus("Offline speech output failed. The reply remains available as text.");
            listener.onSpeechCompleted();
        }
    }

    public boolean isSpeaking() {
        return speaking;
    }

    /** Stops and releases the current microphone turn without ending the call. */
    public void stopListening() {
        stopRecognizer();
    }

    /** Stops any active or pending local voice output without ending the call. */
    public void stopSpeech() {
        pendingSpeech = null;
        activeUtteranceId = null;
        speechGeneration++;
        speaking = false;
        if (tts != null) {
            try { tts.stop(); } catch (Throwable ignored) { }
        }
    }

    private boolean isCurrentTurn(RecognitionTurn turn) {
        return !closed && activeTurn == turn && !turn.finished;
    }

    private boolean finishRecognitionTurn(RecognitionTurn turn, boolean cancel) {
        if (activeTurn != turn || turn.finished) return false;
        turn.finished = true;
        activeTurn = null;
        if (cancel) {
            try { turn.recognizer.cancel(); } catch (Throwable ignored) { }
        }
        try { turn.recognizer.destroy(); } catch (Throwable ignored) { }
        return true;
    }

    private boolean isCurrentUtterance(String utteranceId) {
        return !closed && utteranceId != null && utteranceId.equals(activeUtteranceId);
    }

    private void finishSpeechTurn(String utteranceId) {
        activity.runOnUiThread(() -> {
            if (!isCurrentUtterance(utteranceId)) return;
            activeUtteranceId = null;
            speaking = false;
            listener.onSpeechCompleted();
        });
    }

    private void completePendingWithoutAudio() {
        if (pendingSpeech == null) return;
        pendingSpeech = null;
        if (!closed) listener.onSpeechCompleted();
    }

    private void stopRecognizer() {
        RecognitionTurn turn = activeTurn;
        if (turn != null) finishRecognitionTurn(turn, true);
    }

    @Override
    public void close() {
        if (closed) return;
        closed = true;
        stopRecognizer();
        pendingSpeech = null;
        activeUtteranceId = null;
        speechGeneration++;
        if (tts != null) {
            try { tts.stop(); } catch (Throwable ignored) { }
            try { tts.shutdown(); } catch (Throwable ignored) { }
            tts = null;
        }
        ttsReady = false;
        speaking = false;
        offlineVoice = null;
    }
}
