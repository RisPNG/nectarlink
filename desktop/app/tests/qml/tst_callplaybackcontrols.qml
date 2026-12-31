// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
import QtQuick
import QtTest
import app.nectarlink

Item {
    id: root
    width: 500
    height: 400

    CallVolumeSlider { id: homeVolume; x: 20; y: 20 }
    CallVolumeSlider { id: settingsVolume; x: 20; y: 80 }

    TestCase {
        name: "CallPlaybackControls"
        when: windowShown

        function init() {
            PhoneCall.active = false
            PhoneCall.callPlaybackVolume = 100
            PhoneCall.savedCallVolume = -1
        }

        function test_volume_changes_on_both_pages_and_saves_after_movement() {
            homeVolume.forceActiveFocus()
            keyClick(Qt.Key_Left)
            compare(homeVolume.value, 95)
            compare(settingsVolume.value, 95)
            compare(PhoneCall.savedCallVolume, -1)
            tryCompare(PhoneCall, "savedCallVolume", 95)
        }
    }
}
