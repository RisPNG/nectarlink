// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
package app.nectarlink.android.mirror

import app.nectarlink.core.mirrorSoundConfig
import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.os.Build
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import app.nectarlink.android.elevated.Elevated
import app.nectarlink.android.elevated.ElevatedAudioStream
import app.nectarlink.core.MirrorAudioRoutes
import app.nectarlink.core.MirrorSendResult
import app.nectarlink.core.MirrorStream
import app.nectarlink.core.VideoPacketKind
import app.nectarlink.core.mirrorAudioConfig
import app.nectarlink.core.mirrorOpusConfig
import app.nectarlink.core.mirrorRoutedSoundConfig
import app.nectarlink.services.client.NectarlinkServiceContract

/**
 * The phone's sound: what apps play (media, games, and apps that don't say),
 * as 48 kHz stereo PCM in 10 ms packets, none while it's silent
 * ([SilenceGate]). Taken through the Elevated helper's fixed-gain mix when
 * available, and through Android 10+ [AudioPlaybackCaptureConfiguration] when
 * sharing through MediaProjection. To a PC that plays Opus, it goes compressed
 * ([OpusSoundEncoder], #1043).
 */
class SoundCapture(
    private val projection: MediaProjection?,
    private val stream: MirrorStream,
    /** Whether the PC plays Opus (`mirror.audio.opus`); the sound goes as PCM otherwise. */
    private val pcPlaysOpus: Boolean = false,
    /** Called right when the PC stream closes, before the Elevated submix releases the speaker. */
    private val onStreamLost: () -> Unit = {},
    /** Called for each packet that went to the PC, on the capture's thread. */
    private val onSent: () -> Unit = {},
    /**
     * The helper a PC started over the cable (its number) ended: waits for another on the
     * capture's thread, and says whether the sound may go on ([CableReturn]).
     */
    private val comesBack: (Long) -> Boolean = { false },
    private val audioRoutes: MirrorAudioRoutes? = null,
    /** Leave local playback running where the phone can. */
    private val keepSoundOnPhone: Boolean = false,
    /** Say in the sound's format how it was captured. */
    private val reportCaptureMode: Boolean = false,
    /** Called once the sound stops (the PC stopped listening, or capture failed). */
    private val onEnded: () -> Unit = {},
) {
    @Volatile private var running = false
    @Volatile private var elevatedSocket: ElevatedAudioStream? = null
    @Volatile private var thread: Thread? = null

    /** Whether any sound got as far as being sent. */
    @Volatile
    var sentSound = false
        private set

    /** Elapsed realtime when [SilenceGate] last heard audible sound in this session, or 0. */
    @Volatile
    var lastSoundAtMs = 0L
        private set

    /** When the first sound came (elapsed realtime, in nanoseconds), or 0. */
    private var soundStartedAt = 0L

    private val endPauseGate = PhoneSoundPause.EndPauseGate()

    /** Whether restoring speaker volume after stopping this capture should wait for media pause (#1445). */
    internal val shouldDelayUnmute: Boolean
        get() = endPauseGate.shouldDelayUnmute

    /** Runs the one-shot pause-on-stop check for this capture session. */
    internal fun runEndPauseOnce(pause: () -> Boolean): Boolean = endPauseGate.runOnce(pause)

    fun start() {
        if (audioRoutes != null) {
            running = true
            thread = Thread({ runRouted(audioRoutes) }, "app-sound-capture").apply {
                priority = Thread.MAX_PRIORITY
                start()
            }
            return
        }
        running = true
        val worker = Thread({
            var sender: SoundSender? = null
            try {
                val out = SoundSender.open(stream, pcPlaysOpus)
                sender = out
                if (keepSoundOnPhone) {
                    if (running && Elevated.canKeepAudioOnPhone()) captureElevated(out, keepOnPhone = true)
                } else if (running && Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO)) {
                    captureElevated(out, keepOnPhone = false)
                }
                // Android's own playback capture leaves the sound on the phone too.
                if (running && !sentSound && projection != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    captureProjection(projection, out)
                }
            } catch (_: InterruptedException) {
                // Stopped while waiting to try the helper again.
            } catch (e: Exception) {
                if (running) Log.w(TAG, "sound capture stopped", e)
            } finally {
                sender?.release()
                running = false
                if (thread === Thread.currentThread()) thread = null
                elevatedSocket = null
                stream.end()
                onEnded()
            }
        }, "sound-capture").apply {
            priority = Thread.MAX_PRIORITY
        }
        thread = worker
        worker.start()
    }

    private fun runRouted(routes: MirrorAudioRoutes) {
        var finishedWithConfig = false
        try {
            val routed = Elevated.openRoutedAudio(routes.apps, keepOnPhone = false)
            if (routed == null) {
                if (running) {
                    stream.finishWithConfig(routedConfig(routes.nonce, emptyList()))
                    finishedWithConfig = true
                }
                return
            }
            routed.stream.use { socket ->
                elevatedSocket = socket
                if (!running || stream.send(VideoPacketKind.CONFIG, 0u, routedConfig(routes.nonce, routed.slots)) == MirrorSendResult.CLOSED) return
                val input = socket.inputStream
                val packet = ByteArray(PACKET_BYTES + 1)
                val started = SystemClock.elapsedRealtimeNanos()
                while (running) {
                    var filled = 0
                    while (filled < packet.size && running) {
                        val count = input.read(packet, filled, packet.size - filled)
                        if (count <= 0) return
                        filled += count
                    }
                    if (!running || packet[0].toUByte() !in routed.slots) return
                    sentSound = true
                    val time = ((SystemClock.elapsedRealtimeNanos() - started) / 1000).toULong()
                    if (stream.send(VideoPacketKind.FRAME, time, packet.copyOf()) == MirrorSendResult.CLOSED) return
                }
                onSent()
            }
        } catch (e: Exception) {
            if (running) Log.w(TAG, "app sound capture stopped", e)
        } finally {
            elevatedSocket = null
            running = false
            if (!finishedWithConfig) stream.end()
            onEnded()
        }
    }

    private fun routedConfig(nonce: ULong, slots: List<UByte>): ByteArray =
        mirrorRoutedSoundConfig(RATE.toUInt(), CHANNELS.toUByte(), nonce, ByteArray(slots.size) { slots[it].toByte() })

    private fun captureElevated(out: SoundSender, keepOnPhone: Boolean) {
        var attempt = 0
        while (running) {
            val helper = CableReturn.cableHelper()
            val helperEnded = captureElevatedOnce(out, keepOnPhone)
            if (helperEnded && running && sentSound && helper != null && comesBack(helper)) continue
            if (!retryHelper(attempt, sentSound, helperEnded && running)) return
            // The helper gave nothing: most likely the last session's capture
            // still holds the phone's sound (#1327). One more try, after it lets go.
            Log.i(TAG, "the helper sent no sound; trying once more")
            attempt++
            Thread.sleep(HELPER_RETRY_MS)
        }
    }

    /**
     * One capture through the helper. True when the helper ended it (no stream,
     * or its stream closed), false when this side or the PC did.
     */
    private fun captureElevatedOnce(out: SoundSender, keepOnPhone: Boolean): Boolean {
        val sock = Elevated.openAudioStream(keepOnPhone) ?: return true
        elevatedSocket = sock
        // Stopped while it opened: `stop` couldn't close it yet.
        if (!running) {
            runCatching { sock.close() }
            return false
        }
        try {
            return capture(sock.inputStream::read, out, if (keepOnPhone) "copy" else "device")
        } catch (e: Exception) {
            if (running) Log.w(TAG, "elevated sound capture stopped", e)
            return true
        } finally {
            if (elevatedSocket === sock) elevatedSocket = null
            runCatching { sock.close() }
        }
    }

    @androidx.annotation.RequiresApi(Build.VERSION_CODES.Q)
    @SuppressLint("MissingPermission")
    private fun captureProjection(projection: MediaProjection, out: SoundSender) {
        val config = AudioPlaybackCaptureConfiguration.Builder(projection)
            .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
            .addMatchingUsage(AudioAttributes.USAGE_GAME)
            .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
            .build()
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(RATE)
            .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
            .build()
        val minimum = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_STEREO, AudioFormat.ENCODING_PCM_16BIT)
        val record = AudioRecord.Builder()
            .setAudioFormat(format)
            .setBufferSizeInBytes(maxOf(minimum, PACKET_BYTES * 8))
            .setAudioPlaybackCaptureConfig(config)
            .build()
        try {
            if (!running || record.state != AudioRecord.STATE_INITIALIZED) return
            record.startRecording()
            capture(record::read, out, "media_only")
        } finally {
            runCatching { record.stop() }
            record.release()
        }
    }

    /**
     * Sends what [read] gives until stopped, none of it while the phone is
     * silent (see [SilenceGate]). True when the source ended it, false when
     * this side or the PC did.
     */
    private fun capture(read: (ByteArray, Int, Int) -> Int, out: SoundSender, mode: String): Boolean {
        val packet = ByteArray(PACKET_BYTES)
        val gate = SilenceGate()
        // Another helper's sound goes on in the same format and time.
        var returned = sentSound
        while (running) {
            var filled = 0
            while (filled < packet.size && running) {
                val count = read(packet, filled, packet.size - filled)
                if (count <= 0) return true
                filled += count
            }
            if (!running) return false
            if (returned) {
                returned = false
                endPauseGate.playsAgain()
            }
            if (!sentSound) {
                sentSound = true
                soundStartedAt = SystemClock.elapsedRealtimeNanos()
                if (!out.config(mode.takeIf { reportCaptureMode })) {
                    onStreamLost()
                    return false
                }
            }
            if (!gate.shouldSend(packet)) continue
            if (gate.lastPacketAudible) lastSoundAtMs = SystemClock.elapsedRealtime()
            val time = (SystemClock.elapsedRealtimeNanos() - soundStartedAt) / 1000
            if (!out.send(packet, time)) {
                onStreamLost()
                return false
            }
            onSent()
        }
        return false
    }

    fun stop() {
        running = false
        runCatching { elevatedSocket?.close() }
        elevatedSocket = null
        val worker = thread
        thread = null
        if (worker != null && worker !== Thread.currentThread()) {
            worker.interrupt()
        }
    }

    /**
     * Sends the sound's format, then its packets: as PCM, or through
     * [encoder] as Opus when the PC plays it and the phone has an encoder.
     */
    private class SoundSender(private val stream: MirrorStream, private val encoder: OpusSoundEncoder?) {
        /** Sends the format, with how the sound was captured if [capture] says; false once the PC stopped listening. */
        fun config(capture: String?): Boolean {
            val format = when {
                capture != null -> mirrorSoundConfig(RATE.toUInt(), CHANNELS.toUByte(), encoder != null, capture)
                encoder != null -> mirrorOpusConfig(CHANNELS.toUByte())
                else -> mirrorAudioConfig(RATE.toUInt(), CHANNELS.toUByte())
            }
            return stream.send(VideoPacketKind.CONFIG, 0u, format) != MirrorSendResult.CLOSED
        }

        /**
         * Sends one packet of PCM captured [timeUs] in; false once the PC
         * stopped listening or the encoder failed. An encoder failure is
         * caught here, so the Elevated path never takes it for the helper's.
         */
        fun send(packet: ByteArray, timeUs: Long): Boolean {
            val opus = encoder ?: return stream.send(VideoPacketKind.FRAME, timeUs.toULong(), packet.copyOf()) != MirrorSendResult.CLOSED
            return encodeOrStop({ Log.w(TAG, "the Opus encoder failed; the sound stops", it) }) {
                opus.encode(packet, packet.size, timeUs) { bytes, time ->
                    stream.send(VideoPacketKind.FRAME, time.coerceAtLeast(0L).toULong(), bytes) != MirrorSendResult.CLOSED
                }
            }
        }

        fun release() {
            encoder?.release()
        }

        companion object {
            fun open(stream: MirrorStream, pcPlaysOpus: Boolean): SoundSender {
                val encoder = if (OpusSoundEncoder.wanted(pcPlaysOpus)) OpusSoundEncoder.create(CHANNELS) else null
                return SoundSender(stream, encoder)
            }
        }
    }

    companion object {
        private const val TAG = "SoundCapture"
        private const val RATE = 48_000
        private const val CHANNELS = 2
        /** 10 ms of 16-bit stereo. */
        private const val PACKET_BYTES = RATE / 100 * CHANNELS * 2

        /** How many times the helper is asked before its capture counts as failed. */
        internal const val HELPER_TRIES = 2

        /** The pause before asking the helper again, for its last capture to let go. */
        internal const val HELPER_RETRY_MS = 750L

        /**
         * Whether to ask the helper again after try [attempt] (from 0): only when
         * the helper itself ended it before any sound, and tries are left.
         */
        internal fun retryHelper(attempt: Int, sentSound: Boolean, helperEnded: Boolean): Boolean =
            helperEnded && !sentSound && attempt + 1 < HELPER_TRIES

        /**
         * Runs [encode]; an exception from it (the encoder stuck or broken)
         * goes to [failed] and counts as this side stopping the sound: false,
         * as when the PC stops listening, not as the helper ending it.
         */
        internal inline fun encodeOrStop(failed: (Exception) -> Unit, encode: () -> Boolean): Boolean =
            try {
                encode()
            } catch (e: Exception) {
                failed(e)
                false
            }

        /** Whether this phone can share its sound (Elevated helper or Android 10+ with RECORD_AUDIO). */
        fun canCapture(context: Context): Boolean =
            Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO) ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                    ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
    }
}
