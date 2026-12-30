import QtQuick
import QtMultimedia

// Video wallpaper surface, loaded on demand by Background.qml. It lives in its
// own file so QtMultimedia - and with it the FFmpeg backend's CUDA/VDPAU
// probing, which opens the NVIDIA device nodes - is only imported when a video
// wallpaper is actually playing. On a still wallpaper those probes keep an
// offload-only dGPU awake in hybrid mode.
Item {
    id: root

    property string source: ""
    property bool coverRequested: false
    property int resumePosition: 0
    readonly property int position: player.position
    readonly property bool hasVideo: player.hasVideo

    function syncPlayback() {
        if (player.mediaStatus === MediaPlayer.NoMedia)
            return
        if (root.coverRequested)
            player.pause()
        else
            player.play()
    }

    onCoverRequestedChanged: root.syncPlayback()

    VideoOutput {
        id: videoOut
        anchors.fill: parent
        fillMode: VideoOutput.PreserveAspectCrop
    }

    MediaPlayer {
        id: player
        source: root.source
        videoOutput: videoOut
        loops: MediaPlayer.Infinite
        autoPlay: !root.coverRequested
        onMediaStatusChanged: {
            if (player.mediaStatus === MediaPlayer.LoadedMedia && root.resumePosition > 0) {
                if (player.seekable)
                    player.position = root.resumePosition
                root.resumePosition = 0
            }
        }
    }
}
