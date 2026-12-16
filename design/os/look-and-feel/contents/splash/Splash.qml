// XynOS Plasma splash: the end of the boot clip (the hand settles and the logo prints in) while the desktop starts.
// Frames images/s0.jpg .. s@last@.jpg, 24 a second; the last one (the logo) stays until Plasma is ready.
import QtQuick

Rectangle {
    id: root
    color: "#11171D"

    // Set by ksplashqml as the desktop comes up (1 to 6). The animation runs on its own clock instead.
    property int stage
    property int frame: 0
    readonly property int last: @last@

    Image {
        anchors.fill: parent
        fillMode: Image.PreserveAspectCrop
        // Loaded on the frame it is needed: decoding one picture takes far less than the 42 ms a frame lasts.
        asynchronous: false
        cache: false
        smooth: true
        source: "images/s" + root.frame + ".jpg"
    }

    Timer {
        interval: 1000 / 24
        repeat: true
        running: root.frame < root.last
        onTriggered: root.frame += 1
    }
}
