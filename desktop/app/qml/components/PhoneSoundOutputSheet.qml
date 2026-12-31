// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
import QtQuick
import app.nectarlink

// Picks the outputs a phone's sound, and each of its apps, plays on.
Sheet {
    id: phoneSoundOutputSheet

    // The page it opens over, which limits how tall its list gets.
    required property Item page
    cardWidth: 440
    property var devices: []
    property string deviceId: ""
    property string view: "global"
    property var app: null
    property bool saveFailed: false
    readonly property string output: devices.some(device => device.id === Preferences.phoneSoundOutput)
        ? Preferences.phoneSoundOutput : ""
    readonly property var overrides: Preferences.phoneAppOutputsRevision >= 0
        ? JSON.parse(Preferences.phoneAppOutputs(deviceId)) : ({})
    readonly property bool appRoutingAvailable: AppController.capsRevision >= 0
        && MediaList.phoneAppRoutingAvailable(deviceId)
    readonly property string loadState: Mirror.appsDevice === deviceId ? Mirror.appsState : ""
    readonly property var appList: {
        const installed = Mirror.appsDevice === deviceId ? JSON.parse(Mirror.apps) : []
        const saved = Object.keys(overrides)
        const unknown = saved.filter(pkg => !installed.some(app => app.pkg === pkg))
        const query = appOutputSearch.text.trim().toLowerCase()
        return installed.concat(unknown.map(pkg => ({ pkg: pkg, label: pkg })))
            .filter(app => !query || app.label.toLowerCase().includes(query) || app.pkg.toLowerCase().includes(query))
            .sort((a, b) => Number(saved.includes(b.pkg)) - Number(saved.includes(a.pkg))
                || a.label.localeCompare(b.label))
    }

    function openFor(device) {
        deviceId = device
        devices = JSON.parse(MediaList.phoneSoundOutputs())
        view = "global"
        app = null
        appOutputSearch.text = ""
        open()
    }

    function openApps() {
        view = "apps"
        loadAppsIfNeeded()
    }

    function loadAppsIfNeeded() {
        if (opened && view === "apps" && appRoutingAvailable && (!loadState || loadState === "failed"))
            Mirror.loadApps(deviceId)
    }

    onAppRoutingAvailableChanged: loadAppsIfNeeded()

    function endpointName(id) {
        if (id === "")
            return qsTranslate("HomePage", "System default")
        return devices.find(device => device.id === id)?.name || qsTranslate("HomePage", "Unavailable output")
    }

    Column {
        width: parent.width
        spacing: 12
        Txt {
            width: parent.width
            text: phoneSoundOutputSheet.view === "global" ? qsTranslate("HomePage", "Phone sound output")
                : phoneSoundOutputSheet.view === "apps" ? qsTranslate("HomePage", "App outputs")
                : phoneSoundOutputSheet.app?.label || ""
            role: "headline"
            wrapMode: Text.WordWrap
        }

        Column {
            width: parent.width
            visible: phoneSoundOutputSheet.view === "global"
            spacing: 4
            Button {
                width: parent.width
                variant: "outline"
                iconPath: Icons.apps
                text: qsTranslate("HomePage", "App outputs")
                onClicked: phoneSoundOutputSheet.openApps()
            }
            Repeater {
                model: [{ id: "", name: qsTranslate("HomePage", "System default") }].concat(phoneSoundOutputSheet.devices)
                delegate: Button {
                    required property var modelData
                    readonly property bool selected: modelData.id === phoneSoundOutputSheet.output
                    width: parent.width
                    variant: selected ? "tonal" : "text"
                    iconPath: selected ? Icons.check : Icons.speaker
                    text: modelData.name
                    Accessible.checkable: true
                    Accessible.checked: selected
                    onClicked: {
                        Preferences.choosePhoneSoundOutput(modelData.id)
                        phoneSoundOutputSheet.close()
                    }
                }
            }
        }

        Column {
            width: parent.width
            visible: phoneSoundOutputSheet.view === "apps"
            spacing: 8
            Txt {
                width: parent.width
                role: "body"
                muted: true
                wrapMode: Text.WordWrap
                text: qsTranslate("HomePage", "Restart Phone sound on this PC after adding or removing an app output.")
            }
            Rectangle {
                width: parent.width
                height: 40
                visible: phoneSoundOutputSheet.appRoutingAvailable
                    || Object.keys(phoneSoundOutputSheet.overrides).length > 0
                radius: Theme.radiusSm
                color: Theme.surfaceContainerHighest
                border.color: appOutputSearch.activeFocus ? Theme.primary : Theme.outlineVariant
                border.width: appOutputSearch.activeFocus ? 2 : 1
                TextInput {
                    id: appOutputSearch
                    anchors.fill: parent
                    anchors.leftMargin: 12
                    anchors.rightMargin: 12
                    verticalAlignment: Text.AlignVCenter
                    clip: true
                    font.family: Theme.fontUi
                    font.pixelSize: 14
                    color: Theme.surfaceContent
                    selectByMouse: true
                    Accessible.name: qsTranslate("HomePage", "Search apps")
                    Txt {
                        anchors.verticalCenter: parent.verticalCenter
                        visible: !appOutputSearch.text
                        muted: true
                        text: qsTranslate("HomePage", "Search apps")
                    }
                }
            }
            Txt {
                width: parent.width
                visible: text.length > 0
                role: "body"
                muted: true
                wrapMode: Text.WordWrap
                text: !phoneSoundOutputSheet.appRoutingAvailable
                    ? qsTranslate("HomePage", "App outputs require an updated Android app and Elevated mode.")
                    : phoneSoundOutputSheet.loadState === "failed" ? Mirror.appsError
                    : phoneSoundOutputSheet.loadState === "ready"
                        ? (phoneSoundOutputSheet.appList.length ? "" : qsTranslate("HomePage", "No apps match."))
                        : qsTranslate("HomePage", "Getting the phone's apps…")
            }
            Button {
                visible: phoneSoundOutputSheet.appRoutingAvailable && phoneSoundOutputSheet.loadState === "failed"
                variant: "text"
                text: qsTranslate("HomePage", "Try again")
                onClicked: Mirror.loadApps(phoneSoundOutputSheet.deviceId)
            }
            ListView {
                id: appOutputsList
                width: parent.width
                height: Math.min(phoneSoundOutputSheet.appList.length * 44, 264,
                                 Math.max(88, page.height - 256))
                visible: phoneSoundOutputSheet.appList.length > 0
                model: phoneSoundOutputSheet.appList
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                delegate: Button {
                    required property var modelData
                    readonly property var endpoint: phoneSoundOutputSheet.overrides[modelData.pkg]
                    width: appOutputsList.width
                    height: 44
                    enabled: endpoint !== undefined || phoneSoundOutputSheet.appRoutingAvailable
                    variant: endpoint === undefined ? "text" : "tonal"
                    iconPath: Icons.speaker
                    text: endpoint === undefined ? modelData.label
                        : qsTranslate("HomePage", "%1 · %2").arg(modelData.label).arg(phoneSoundOutputSheet.endpointName(endpoint))
                    onClicked: {
                        phoneSoundOutputSheet.app = modelData
                        phoneSoundOutputSheet.saveFailed = false
                        phoneSoundOutputSheet.view = "appOutput"
                    }
                }
                ScrollRail { flick: appOutputsList }
            }
        }

        Column {
            id: appOutputChoices
            width: parent.width
            visible: phoneSoundOutputSheet.view === "appOutput"
            spacing: 4
            readonly property var current: phoneSoundOutputSheet.app
                ? phoneSoundOutputSheet.overrides[phoneSoundOutputSheet.app.pkg] : undefined
            Txt {
                width: parent.width
                visible: appOutputChoices.current !== undefined && appOutputChoices.current !== ""
                    && !phoneSoundOutputSheet.devices.some(device => device.id === appOutputChoices.current)
                role: "body"
                muted: true
                wrapMode: Text.WordWrap
                text: qsTranslate("HomePage", "The selected output is unavailable. This app will use the phone sound output.")
            }
            Repeater {
                model: [{ id: "", name: qsTranslate("HomePage", "Use phone sound output"), inherit: true },
                        { id: "", name: qsTranslate("HomePage", "System default"), inherit: false }]
                    .concat(phoneSoundOutputSheet.devices)
                delegate: Button {
                    required property var modelData
                    readonly property bool inherit: modelData.inherit === true
                    readonly property bool selected: inherit ? appOutputChoices.current === undefined
                        : appOutputChoices.current === modelData.id
                    width: parent.width
                    variant: selected ? "tonal" : "text"
                    iconPath: selected ? Icons.check : Icons.speaker
                    text: modelData.name
                    enabled: inherit || phoneSoundOutputSheet.appRoutingAvailable
                    Accessible.checkable: true
                    Accessible.checked: selected
                    onClicked: {
                        const sheet = phoneSoundOutputSheet
                        if (Preferences.choosePhoneAppOutput(sheet.deviceId, sheet.app.pkg, modelData.id, inherit))
                            sheet.openApps()
                        else
                            sheet.saveFailed = true
                    }
                }
            }
            Txt {
                width: parent.width
                visible: phoneSoundOutputSheet.saveFailed
                role: "body"
                muted: true
                wrapMode: Text.WordWrap
                text: qsTranslate("HomePage", "You can set outputs for up to %1 apps per phone. Clear one before adding another.")
                    .arg(MediaList.phoneAppOutputLimit())
            }
        }

        Row {
            anchors.right: parent.right
            spacing: 8
            Button {
                visible: phoneSoundOutputSheet.view !== "global"
                variant: "text"
                text: qsTranslate("HomePage", "Back")
                onClicked: phoneSoundOutputSheet.view = phoneSoundOutputSheet.view === "apps" ? "global" : "apps"
            }
            Button { variant: "text"; text: qsTranslate("HomePage", "Close"); onClicked: phoneSoundOutputSheet.close() }
        }
    }
}
