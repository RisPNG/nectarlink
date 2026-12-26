// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
package app.nectarlink.android.mirror

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MirrorServicePowerTest {
    @Test
    fun `the phone sound alone keeps the phone on the network`() {
        assertTrue(MirrorService.streaming(screen = false, elevatedScreen = false, sound = true))
    }

    @Test
    fun `a screen stream keeps the phone on the network with or without sound`() {
        assertTrue(MirrorService.streaming(screen = true, elevatedScreen = false, sound = false))
        assertTrue(MirrorService.streaming(screen = false, elevatedScreen = true, sound = false))
        assertTrue(MirrorService.streaming(screen = true, elevatedScreen = false, sound = true))
    }

    @Test
    fun `nothing streaming lets the phone rest`() {
        assertFalse(MirrorService.streaming(screen = false, elevatedScreen = false, sound = false))
    }

    @Test
    fun `turn phone screen off darkens a screen capture below android 15`() {
        // #1298: a Moto G8 Power on Android 11 mirrors by screen capture. Elevated turns its
        // panel off by power mode alone, which leaves the display drawing, as 0.1.5 did.
        assertFalse(MirrorService.captureNeedsPanelOn(30))
        assertTrue(MirrorService.panelOff(screenOff = true, helperDisplay = false, capturing = true, sdk = 30))
        assertTrue(MirrorService.panelOff(screenOff = true, helperDisplay = false, capturing = true, sdk = 34))
    }

    @Test
    fun `from android 15 a screen capture keeps the panel on`() {
        // There the helper can fall back to turning the whole display off, which froze a
        // screen-capture mirror on its last frame (#520).
        assertTrue(MirrorService.captureNeedsPanelOn(35))
        assertFalse(MirrorService.panelOff(screenOff = true, helperDisplay = false, capturing = true, sdk = 35))
        assertFalse(MirrorService.panelOff(screenOff = true, helperDisplay = false, capturing = true, sdk = 37))
    }

    @Test
    fun `the helpers own display goes dark on every release, and only when asked`() {
        assertTrue(MirrorService.panelOff(screenOff = true, helperDisplay = true, capturing = false, sdk = 30))
        assertTrue(MirrorService.panelOff(screenOff = true, helperDisplay = true, capturing = false, sdk = 37))
        assertFalse(MirrorService.panelOff(screenOff = false, helperDisplay = true, capturing = false, sdk = 30))
        assertFalse(MirrorService.panelOff(screenOff = false, helperDisplay = false, capturing = true, sdk = 30))
        // Nothing on screen streams yet (sound alone, or still starting).
        assertFalse(MirrorService.panelOff(screenOff = true, helperDisplay = false, capturing = false, sdk = 30))
    }
}
