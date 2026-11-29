#pragma once
#include "engine.h"
#include <QJsonArray>
namespace Sleeper {
class Client {
  public:
    virtual ~Client() = default;
#ifdef Q_OS_WIN
    virtual QJsonObject status() = 0;
    virtual QJsonObject request(QString op, QJsonObject payload = {}, QJsonObject actor = {}) = 0;
#else
    virtual QJsonObject status();
    virtual QJsonObject request(QString op, QJsonObject payload = {}, QJsonObject actor = {});
#endif
    virtual QJsonArray logs(int limit = 100);
};
QJsonObject userActor(QString source = "cli");
} // namespace Sleeper
