// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
package app.nectarlink.android.mirror

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.core.content.edit
import app.nectarlink.android.NectarlinkApplication
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * How loud a PC plays the phone's sound while it plays there on its own (#577).
 *
 * The sound-sharing banner sets it (`mirror.volume`) and the PC's slider moves
 * it back ([fromPc]). The phone's own volume keys stay with the phone.
 */
object PcSoundVolume {
    private const val PREFS = "pc_sound_volume"

    data class Level(val pcId: String, val percent: Int)

    private val _level = MutableStateFlow<Level?>(null)
    val level = _level.asStateFlow()

    private val main = Handler(Looper.getMainLooper())
    private var context: Context? = null

    /** The phone's sound started playing on [pc]. */
    fun start(context: Context, pc: String) {
        val app = context.applicationContext
        main.post {
            this.context = app
            _level.value = Level(pc, prefs(app).getInt(pc, 100).coerceIn(0, 100))
        }
    }

    /** Its sound is back on the phone. */
    fun stop() {
        main.post {
            _level.value = null
            context = null
        }
    }

    /** [pc] set how loud it plays the phone's sound (its slider). */
    fun fromPc(context: Context, pc: String, level: Int) {
        val app = context.applicationContext
        main.post {
            val clamped = level.coerceIn(0, 100)
            prefs(app).edit { putInt(pc, clamped) }
            if (_level.value?.pcId == pc) _level.value = Level(pc, clamped)
        }
    }

    /** How loud the PC [old] plays it is [new]'s, unless that one has its own. */
    fun move(context: Context, old: String, new: String) {
        val prefs = prefs(context)
        if (!prefs.contains(old)) return
        prefs.edit {
            if (!prefs.contains(new)) putInt(new, prefs.getInt(old, 100))
            remove(old)
        }
    }

    /** [pc] isn't paired any more. */
    fun forget(context: Context, pc: String) = prefs(context).edit { remove(pc) }

    /** The sound-sharing banner sets the PC playback level. */
    fun setLevel(pc: String, level: Int) {
        main.post {
            if (_level.value?.pcId != pc) return@post
            val app = context ?: return@post
            val clamped = level.coerceIn(0, 100)
            _level.value = Level(pc, clamped)
            prefs(app).edit { putInt(pc, clamped) }
            (app as NectarlinkApplication).core.mirrorVolume(pc, clamped)
        }
    }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
}
