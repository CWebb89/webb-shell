// Qt's FFmpeg backend auto-sizes its frame pool from av_cpu_count(), even
// when VAAPI does the decoding. Limit FFmpeg's hint, NOT process affinity.
// The hint is process-wide. Video wallpaper is the only QtMultimedia user;
// share it between outputs and undo it when the last player is released.
#include <QQmlExtensionPlugin>
#include <qqml.h>
extern "C" {
#include <libavutil/cpu.h>
}

class VideoBudget : public QObject {
    // All wallpaper objects live on the shell's GUI thread.
    static inline unsigned users = 0;

public:
    VideoBudget() {
        if (++users == 1)
            av_cpu_force_count(1);
    }

    ~VideoBudget() override {
        if (--users == 0)
            av_cpu_force_count(0);
    }
};

class VideoBudgetPlugin final : public QQmlExtensionPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)
public:
    void registerTypes(const char *uri) override {
        qmlRegisterType<VideoBudget>(uri, 1, 0, "VideoBudget");
    }
};

#include "video-budget.moc"
