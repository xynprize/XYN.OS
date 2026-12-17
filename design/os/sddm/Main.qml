// XynOS login screen for SDDM (Qt 6): the last frame of the boot clip (the logo) with the login box under it.
// Colours are the design tokens (design/tokens/xyn.tokens.json); the face is Barlow Semi Condensed (OFL).
import QtQuick
import QtQuick.Controls.Basic

Rectangle {
    id: root
    width: 1920
    height: 1080
    color: "#11171D"

    readonly property color textPrimary: "#E9EEF1"
    readonly property color textMuted: "#95A2AA"
    readonly property color well: "#12181D"
    readonly property color edge: "#3A4651"
    readonly property color accent: "#FF9E3D"
    readonly property color ring: "#B09BEE"
    readonly property color alarm: "#FF4D5E"
    readonly property real unit: Math.max(1, height / 1080)

    FontLoader { id: face; source: "fonts/BarlowSemiCondensed-600.ttf" }
    FontLoader { id: bold; source: "fonts/BarlowSemiCondensed-700.ttf" }

    Image {
        anchors.fill: parent
        source: "login.jpg"
        fillMode: Image.PreserveAspectCrop
        smooth: true
    }

    function logIn() {
        message.text = ""
        sddm.login(user.text, password.text, session.currentIndex)
    }

    Connections {
        target: sddm
        function onLoginFailed() {
            password.text = ""
            message.text = "That password did not work."
            password.forceActiveFocus()
        }
    }

    component Field: TextField {
        width: 300 * root.unit
        height: 40 * root.unit
        font.family: face.name
        font.pixelSize: 18 * root.unit
        color: root.textPrimary
        placeholderTextColor: root.textMuted
        selectionColor: root.ring
        leftPadding: 12 * root.unit
        background: Rectangle {
            radius: 4 * root.unit
            color: root.well
            opacity: 0.92
            border.width: parent.activeFocus ? 2 : 1
            border.color: parent.activeFocus ? root.ring : root.edge
        }
        Keys.onReturnPressed: root.logIn()
        Keys.onEnterPressed: root.logIn()
    }

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        // Under the logo (which ends at 0.61 of the height in the picture) and above the row of steps (0.9).
        y: parent.height * 0.64
        spacing: 10 * root.unit

        Field {
            id: user
            text: userModel.lastUser
            placeholderText: "User"
        }
        Field {
            id: password
            echoMode: TextInput.Password
            placeholderText: "Password"
            focus: true
        }
        Button {
            id: go
            width: 300 * root.unit
            height: 40 * root.unit
            text: "Log in"
            onClicked: root.logIn()
            contentItem: Text {
                text: go.text
                font.family: bold.name
                font.pixelSize: 18 * root.unit
                color: "#1A1206"
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
            }
            background: Rectangle {
                radius: 4 * root.unit
                color: go.down ? "#E07F1C" : (go.hovered ? "#FFB566" : root.accent)
            }
        }
        Text {
            id: message
            width: 300 * root.unit
            horizontalAlignment: Text.AlignHCenter
            font.family: face.name
            font.pixelSize: 16 * root.unit
            color: root.alarm
        }
    }

    // On the first boot no one has logged in yet: offer the first user instead of an empty field.
    Repeater {
        model: userModel
        delegate: Item {
            required property int index
            required property string name
            Component.onCompleted: if (index === 0 && user.text === "") user.text = name
        }
    }

    // The session to start: the last one used. Kept out of sight; Plasma is the only session.
    ComboBox {
        id: session
        visible: false
        model: sessionModel
        currentIndex: sessionModel.lastIndex
        textRole: "name"
    }

    Row {
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 24 * root.unit
        spacing: 18 * root.unit

        Repeater {
            model: [
                { label: "Restart", allowed: sddm.canReboot, act: function() { sddm.reboot() } },
                { label: "Shut down", allowed: sddm.canPowerOff, act: function() { sddm.powerOff() } }
            ]
            delegate: Text {
                required property var modelData
                visible: modelData.allowed
                text: modelData.label
                font.family: face.name
                font.pixelSize: 16 * root.unit
                color: area.containsMouse ? root.textPrimary : root.textMuted
                MouseArea {
                    id: area
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: parent.modelData.act()
                }
            }
        }
    }

    Component.onCompleted: password.forceActiveFocus()
}
