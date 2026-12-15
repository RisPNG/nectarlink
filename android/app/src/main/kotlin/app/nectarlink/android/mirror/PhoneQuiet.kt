// SPDX-License-Identifier: GPL-3.0-or-later
package app.nectarlink.android.mirror

import android.content.Context
import android.media.AudioManager
import android.util.Log
import androidx.core.content.edit

/** Restores a media volume left at zero by a previous version of sound sharing. */
object PhoneQuiet {
    private const val TAG = "PhoneQuiet"
    private const val PREFS = "phone_quiet"
    private const val KEY_VOLUME = "volume"

    fun restore(context: Context) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val volume = prefs.getInt(KEY_VOLUME, -1)
        if (volume < 0) return
        val audio = context.getSystemService(AudioManager::class.java) ?: return
        val done = giveBack(audio.getStreamVolume(AudioManager.STREAM_MUSIC)) {
            audio.setStreamVolume(AudioManager.STREAM_MUSIC, volume, 0)
        }
        // Kept when it couldn't go back, so the next end (or app start) tries again.
        if (done) prefs.edit(commit = true) { remove(KEY_VOLUME) }
    }

    /**
     * Puts the saved volume back with [setVolume] when the media volume is
     * still 0 ([current]); the user's own stays otherwise. Whether the saved
     * volume can be forgotten: not while putting it back failed.
     */
    internal fun giveBack(current: Int, setVolume: () -> Unit): Boolean {
        if (current != 0) return true
        return runCatching(setVolume)
            .onFailure { Log.w(TAG, "can't give the media volume back", it) }
            .isSuccess
    }
}
