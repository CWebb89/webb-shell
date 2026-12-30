// No display, bus, media file or VAAPI device needed.
#include <QCoreApplication>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QDebug>
#include <memory>
extern "C" {
#include <libavutil/cpu.h>
}

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    QQmlEngine engine;
    QQmlComponent budget(&engine, QUrl::fromLocalFile(argv[1]));
    if (!budget.isReady()) {
        qWarning() << budget.errors();
        return 1;
    }
    const int available = av_cpu_count();
    std::unique_ptr<QObject> a(budget.create()), b(budget.create());
    if (!a || !b || av_cpu_count() != 1) return 2;
    a.reset();
    if (av_cpu_count() != 1) return 3;
    b.reset();
    return av_cpu_count() != available;
}
