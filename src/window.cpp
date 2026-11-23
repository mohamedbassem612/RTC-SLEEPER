#include "window.h"
#include <QApplication>
#include <QDateTime>
#include <QDesktopServices>
#include <QDialog>
#include <QDialogButtonBox>
#include <QDir>
#include <QElapsedTimer>
#include <QGraphicsOpacityEffect>
#include <QHBoxLayout>
#include <QJsonDocument>
#include <QLineEdit>
#include <QListWidget>
#include <QLocale>
#include <QMessageBox>
#include <QPainter>
#include <QProcess>
#include <QPropertyAnimation>
#include <QScrollArea>
#include <QStandardPaths>
#include <QTextEdit>
#include <QClipboard>
#include <QEventLoop>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QScreen>
#include <QTimer>
#include <QToolButton>
#include <QUrl>
#include <QVBoxLayout>
#include <QVariantAnimation>

namespace Sleeper {
namespace {
class DigitAnimation : public QWidget {
  public:
    QString previous, next;
    qreal progress = 0;
    int direction = 1;
    explicit DigitAnimation(QWidget *parent) : QWidget(parent) {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        hide();
    }
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        p.setRenderHint(QPainter::TextAntialiasing);
        p.fillRect(rect(), QColor("#161616"));
        p.setClipRect(rect());
        p.setPen(QColor("#f5f5f5"));
        p.setFont(font());
        auto previousRect = QRectF(rect()).translated(0, -direction * progress * height());
        auto nextRect = previousRect.translated(0, direction * height());
        p.drawText(previousRect, Qt::AlignCenter, previous);
        p.drawText(nextRect, Qt::AlignCenter, next);
    }
};
class TwoDigitSpin : public QSpinBox {
    int previous_ = 0, stepDirection_ = 0;
    DigitAnimation *overlay_;
    QVariantAnimation animation_;

  public:
    TwoDigitSpin() : overlay_(new DigitAnimation(this)) {
        setButtonSymbols(QAbstractSpinBox::NoButtons);
        setAlignment(Qt::AlignCenter);
        animation_.setDuration(115);
        animation_.setStartValue(0.0);
        animation_.setEndValue(1.0);
        animation_.setEasingCurve(QEasingCurve::OutCubic);
        connect(&animation_, &QVariantAnimation::valueChanged, this, [this](QVariant value) {
            overlay_->progress = value.toReal();
            overlay_->update();
        });
        connect(&animation_, &QVariantAnimation::finished, overlay_, &QWidget::hide);
        connect(this, &QSpinBox::valueChanged, this, [this](int value) {
            const int old = previous_;
            previous_ = value;
            if (!isVisible() || !isEnabled())
                return;
            animation_.stop();
            overlay_->setObjectName(objectName() + "DigitAnimation");
            overlay_->setGeometry(lineEdit()->geometry());
            overlay_->setFont(lineEdit()->font());
            overlay_->previous = textFromValue(old);
            overlay_->next = textFromValue(value);
            overlay_->direction = stepDirection_ ? stepDirection_ : (value > old ? 1 : -1);
            overlay_->progress = 0;
            overlay_->show();
            overlay_->raise();
            animation_.start();
        });
    }

  protected:
    bool event(QEvent *event) override {
        if (event->type() == QEvent::Hide ||
            (event->type() == QEvent::EnabledChange && !isEnabled())) {
            animation_.stop();
            overlay_->hide();
        }
        return QSpinBox::event(event);
    }
    void stepBy(int steps) override {
        stepDirection_ = steps >= 0 ? 1 : -1;
        QSpinBox::stepBy(steps);
        stepDirection_ = 0;
    }
    QString textFromValue(int value) const override {
        return QString::number(value).rightJustified(2, '0');
    }
};
class HoldArrow : public QToolButton {
    QTimer repeat_;
    QElapsedTimer held_;
    QSpinBox *field_;
    int direction_;
    void step() {
        if (direction_ > 0)
            field_->stepUp();
        else
            field_->stepDown();
    }

  public:
    HoldArrow(QSpinBox *field, int direction) : field_(field), direction_(direction) {
        setFixedSize(36, 23);
        setCursor(Qt::PointingHandCursor);
        setAutoRepeat(false);
        setObjectName(field->objectName() + (direction > 0 ? "Increase" : "Decrease"));
        const auto description = direction > 0 ? "Increase / زيادة" : "Decrease / تقليل";
        setToolTip(description);
        setAccessibleName(description);
        repeat_.setTimerType(Qt::PreciseTimer);
        connect(this, &QToolButton::pressed, this, [this] {
            held_.start();
            step();
            repeat_.start(400);
        });
        connect(this, &QToolButton::released, &repeat_, &QTimer::stop);
        connect(&repeat_, &QTimer::timeout, this, [this] {
            if (!isDown() || !isEnabled() || !isVisible()) {
                repeat_.stop();
                return;
            }
            step();
            // Ramp gently from about 4 steps/s to a hard cap of 7 steps/s.
            repeat_.start(qMax(140, 280 - int(held_.elapsed() / 25)));
        });
    }

  protected:
    bool event(QEvent *event) override {
        if (event->type() == QEvent::Hide || event->type() == QEvent::UngrabMouse ||
            (event->type() == QEvent::EnabledChange && !isEnabled()))
            repeat_.stop();
        return QToolButton::event(event);
    }
    void paintEvent(QPaintEvent *event) override {
        QToolButton::paintEvent(event);
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(QPen(isEnabled() ? QColor("#eeeeee") : QColor("#444444"), 1.8, Qt::SolidLine,
                      Qt::RoundCap, Qt::RoundJoin));
        const qreal middle = height() / 2.0;
        const qreal tip = middle - direction_ * 3;
        const qreal edge = middle + direction_ * 3;
        p.drawPolyline(QPolygonF{QPointF(12, edge), QPointF(18, tip), QPointF(24, edge)});
    }
};
QWidget *steppingField(QSpinBox *field) {
    auto *container = new QWidget;
    auto *column = new QVBoxLayout(container);
    column->setContentsMargins(0, 0, 0, 0);
    column->setSpacing(3);
    auto *arrows = new QHBoxLayout;
    arrows->setSpacing(6);
    arrows->addWidget(new HoldArrow(field, 1));
    arrows->addWidget(new HoldArrow(field, -1));
    column->addLayout(arrows);
    column->addWidget(field);
    return container;
}
QLabel *label(QString s, QString role = "", QWidget *parent = nullptr) {
    auto *l = new QLabel(s, parent);
    l->setProperty("role", role);
    return l;
}
QPushButton *button(QString s, QString name = "") {
    auto *b = new QPushButton(s);
    b->setObjectName(name);
    b->setCursor(Qt::PointingHandCursor);
    b->setMinimumHeight(48);
    return b;
}
QString remaining(qint64 seconds, bool ar = false, bool showSeconds = true) {
    seconds = qMax(qint64(0), seconds);
    auto out = QString(ar ? "%1 س %2 د" : "%1 h %2 min").arg(seconds / 3600).arg(seconds / 60 % 60);
    return showSeconds ? out + QString(ar ? " %1 ث" : " %1 s").arg(seconds % 60) : out;
}
QString timeLabel(QJsonValue v) {
    return v.isDouble() ? QLocale(QLocale::English)
                              .toString(QDateTime::fromSecsSinceEpoch(v.toInteger()),
                                        "ddd, dd MMM · hh:mm AP")
                        : "—";
}
class Ring : public QFrame {
  public:
    double progress = 0;
    explicit Ring(QWidget *p = nullptr) : QFrame(p) {
        setFixedSize(370, 370);
    }
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        QRectF r(12, 12, width() - 24, height() - 24);
        p.setPen(QPen(QColor("#242424"), 10));
        p.drawEllipse(r);
        p.setPen(QPen(Qt::white, 10, Qt::SolidLine, Qt::RoundCap));
        p.drawArc(r, 90 * 16, -int(qBound(0.02, progress, 1.0) * 360 * 16));
    }
};
const char *appStyle = R"(
QWidget { background: #000; color: #f5f5f5; font-family: 'Noto Sans', 'DejaVu Sans'; font-size: 15px; }
QFrame[role="card"] { background: #0c0c0c; border: 1px solid #292929; border-radius: 18px; }
QLabel { background: transparent; border: none; color: #f5f5f5; }
QLabel[role="title"] {font-size: 30px; font-weight: 700;}
QLabel[role="heading"] {font-size: 21px; font-weight: 600;}
QLabel[role="muted"] {color: #999; font-size: 13px;}
QLabel[role="duration"] {font-size: 27px; font-weight: 700;}
QLabel[role="badge"] {color: #ddd; border: 1px solid #444; border-radius: 15px; padding: 8px 16px;}
QPushButton {background: #111; color: #eee; border: 1px solid #383838; border-radius: 13px; padding: 8px 18px; font-weight: 600;}
QPushButton:hover {background: #242424; border-color: #888;}
QPushButton:pressed {background: #333;}
QPushButton#primary {background: #f5f5f5; color: #050505; border: none; font-size: 18px;}
QPushButton#primary:hover {background: #ccc;}
QPushButton:disabled {color: #555; background: #080808; border-color: #222;}
QSpinBox,QComboBox {background: #161616; border: 1px solid #444; border-radius: 9px; padding: 8px; min-height: 28px; font-size: 21px;}
QSpinBox:disabled,QComboBox:disabled {background: #080808; color: #444; border-color: #222;}
QLabel:disabled {color: #777;}
QTextEdit {background:#080808; color:#ddd; border:1px solid #333; border-radius:10px; padding:10px; font-family:monospace; font-size:12px;}
QDialog {background:#000;}
QToolTip {background:#222; color:#fff; border:1px solid #555;}
QToolButton {background:#151515; border:1px solid #444; border-radius:6px; padding:0;}
QToolButton:hover {background:#303030; border-color:#999;}
QToolButton:pressed {background:#454545; border-color:#eee;}
QToolButton:disabled {background:#080808; border-color:#222;}
)";
} // namespace
ToggleSwitch::ToggleSwitch(QWidget *parent) : QAbstractButton(parent) {
    setCheckable(true);
    setFocusPolicy(Qt::StrongFocus);
    setCursor(Qt::PointingHandCursor);
    setSizePolicy(QSizePolicy::Fixed, QSizePolicy::Fixed);
    animation_.setDuration(180);
    animation_.setEasingCurve(QEasingCurve::InOutCubic);
    connect(&animation_, &QVariantAnimation::valueChanged, this, [this](QVariant value) {
        position_ = value.toReal();
        update();
    });
    connect(this, &QAbstractButton::toggled, this, [this](bool on) {
        animation_.stop();
        const qreal target = on ? 1.0 : 0.0;
        if (!isVisible()) {
            position_ = target;
            update();
            return;
        }
        animation_.setStartValue(position_);
        animation_.setEndValue(target);
        animation_.start();
    });
}
QSize ToggleSwitch::sizeHint() const {
    return QSize(56, 32);
}
void ToggleSwitch::hideEvent(QHideEvent *event) {
    animation_.stop();
    position_ = isChecked() ? 1.0 : 0.0;
    QAbstractButton::hideEvent(event);
}
void ToggleSwitch::paintEvent(QPaintEvent *) {
    QPainter p(this);
    p.setRenderHint(QPainter::Antialiasing);
    const QRectF track(2, (height() - 28) / 2.0, width() - 4, 28);
    const int shade = qRound(30 + position_ * 195);
    p.setPen(QPen(isEnabled() ? QColor("#666666") : QColor("#333333"), 1));
    p.setBrush(isEnabled() ? QColor(shade, shade, shade) : QColor("#171717"));
    p.drawRoundedRect(track, 14, 14);
    // The thumb always travels horizontally; RTL mirrors which side is on.
    const qreal position = layoutDirection() == Qt::RightToLeft ? 1.0 - position_ : position_;
    const qreal x = track.left() + 4 + position * (track.width() - 28);
    const int thumb = qRound(245 - position_ * 220);
    p.setPen(Qt::NoPen);
    p.setBrush(isEnabled() ? QColor(thumb, thumb, thumb) : QColor("#555555"));
    p.drawEllipse(QRectF(x, track.top() + 4, 20, 20));
    if (hasFocus()) {
        p.setBrush(Qt::NoBrush);
        p.setPen(QPen(QColor("#aaaaaa"), 1, Qt::DotLine));
        p.drawRoundedRect(track.adjusted(-2, -2, 2, 2), 16, 16);
    }
}
TimeInput::TimeInput(QString name, QWidget *parent) : QFrame(parent) {
    setObjectName(name);
    // Keep numeric clock sections in HH:MM order in both interface languages.
    setLayoutDirection(Qt::LeftToRight);
    auto *l = new QHBoxLayout(this);
    l->setContentsMargins(0, 0, 0, 0);
    l->setSpacing(6);
    hour = new TwoDigitSpin;
    hour->setObjectName(name + "Hour");
    hour->setRange(1, 12);
    hour->setWrapping(true);
    hour->setFixedWidth(78);
    hour->setLocale(QLocale::c());
    minute = new TwoDigitSpin;
    minute->setObjectName(name + "Minute");
    minute->setRange(0, 59);
    minute->setWrapping(true);
    minute->setFixedWidth(78);
    minute->setLocale(QLocale::c());
    minute->setDisplayIntegerBase(10);
    period = new QComboBox;
    period->addItems({"AM", "PM"});
    period->setFixedWidth(85);
    l->addWidget(steppingField(hour));
    l->addWidget(label(":"));
    l->addWidget(steppingField(minute));
    l->addWidget(period);
    for (auto *s : {hour, minute})
        connect(s, &QSpinBox::valueChanged, this, [this] {
            if (changed)
                changed();
        });
    connect(period, &QComboBox::currentIndexChanged, this, [this] {
        if (changed)
            changed();
    });
}
QString TimeInput::value() const {
    return QString("%1:%2")
        .arg(hour->value() % 12 + period->currentIndex() * 12, 2, 10, QChar('0'))
        .arg(minute->value(), 2, 10, QChar('0'));
}
void TimeInput::setValue(QString hhmm) {
    auto t = QTime::fromString(hhmm, "HH:mm");
    if (!t.isValid())
        return;
    hour->setValue(t.hour() % 12 == 0 ? 12 : t.hour() % 12);
    minute->setValue(t.minute());
    period->setCurrentIndex(t.hour() >= 12 ? 1 : 0);
}
QString Window::text(QString en, QString ar) const {
    return arabic_ ? ar : en;
}
Window::Window(Client &client, QString file)
    : client_(client),
      settings_(file.isEmpty()
                    ? QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation) +
                          "/preferences.ini"
                    : file,
                QSettings::IniFormat) {
    setWindowTitle("RTC Sleeper");
    setWindowIcon(QIcon::fromTheme("sleep-scheduler"));
    setObjectName("mainWindow");
    {
        // Small laptop screens (768p) cannot show a fixed 720 px window plus panels.
        auto *screen = QGuiApplication::primaryScreen();
        int available = screen ? screen->availableGeometry().height() - 60 : 720;
        setMinimumSize(1000, 660);
        resize(1000, qBound(660, available, 720));
    }
    setStyleSheet(appStyle);
    arabic_ = settings_.value("language", "en").toString() == "ar";
    last_ = QJsonDocument::fromJson(settings_.value("lastConfig").toByteArray()).object();
    if (last_.isEmpty())
        last_ = {{"sleep_time", "02:30"},
                 {"wake_time", "08:00"},
                 {"now", false},
                 {"days", QJsonArray{}}};
    try {
        state_ = client_.status();
    } catch (const std::exception &e) {
        state_ = idleState();
        state_["message"] = e.what();
    }
    build();
    auto *timer = new QTimer(this);
    connect(timer, &QTimer::timeout, this, &Window::autoRefresh);
    timer->start(1000);
}
void Window::build() {
    building_ = true;
    if (layout()) {
        auto *old = layout();
        while (auto *item = old->takeAt(0)) {
            delete item->widget();
            delete item;
        }
        delete old;
    }
    days_.clear();
    setLayoutDirection(arabic_ ? Qt::RightToLeft : Qt::LeftToRight);
    auto *root = new QVBoxLayout(this);
    root->setContentsMargins(34, 26, 34, 24);
    root->setSpacing(20);
    auto *header = new QHBoxLayout;
    auto *titles = new QVBoxLayout;
    titles->addWidget(label("☾  RTC Sleeper", "title"));
    titles->addWidget(
        label(text("Quiet sleep. Wake on time.", "سكون هادئ. إيقاظ في الموعد."), "muted"));
    header->addLayout(titles);
    header->addStretch();
    auto *settings = button(text("⚙  Settings", "⚙  الإعدادات"));
    connect(settings, &QPushButton::clicked, this, &Window::settingsDialog);
    header->addWidget(settings);
    root->addLayout(header);
    pages_ = new QStackedWidget;
    form_ = makeForm();
    dashboard_ = makeDashboard();
    pages_->addWidget(form_);
    pages_->addWidget(dashboard_);
    root->addWidget(pages_, 1);
    root->addWidget(label(text("Closing this window keeps an activated schedule running.",
                               "غلق النافذة يترك الجدول المفعّل يعمل."),
                          "muted"));
    setConfig(last_);
    building_ = false;
    if (state_["config"].isObject() && !editing_)
        setConfig(state_["config"].toObject());
    bool active = state_["config"].isObject();
    pages_->setCurrentWidget(active && !editing_ ? dashboard_ : form_);
    cancelEdit_->setVisible(editing_);
    updateForm();
    updateDashboard();
}
QWidget *Window::makeForm() {
    auto *w = new QWidget;
    auto *l = new QVBoxLayout(w);
    l->setContentsMargins(0, 0, 0, 0);
    l->setSpacing(10);
    auto card = [&](QString title, QString hint) -> QHBoxLayout * {
        auto *f = new QFrame;
        f->setProperty("role", "card");
        auto *row = new QHBoxLayout(f);
        row->setContentsMargins(22, 12, 22, 12);
        auto *words = new QVBoxLayout;
        words->addWidget(label(title, "heading"));
        if (!hint.isEmpty())
            words->addWidget(label(hint, "muted"));
        row->addLayout(words);
        row->addStretch();
        l->addWidget(f);
        return row;
    };
    auto *n = card(text("☾  Sleep Now", "☾  السكون الآن"),
                   text("Verify wake time, then sleep in 5 seconds.",
                        "تحقق من موعد الإيقاظ، ثم ادخل السكون بعد 5 ثوانٍ."));
    now_ = new ToggleSwitch;
    now_->setObjectName("sleepNow");
    now_->setAccessibleName(text("Sleep Now", "السكون الآن"));
    n->addWidget(now_);
    connect(now_, &QAbstractButton::toggled, this, [this] { updateForm(); });
    auto *s = card(text("Sleep at", "السكون الساعة"), "");
    sleepRow_ = s->parentWidget();
    sleepRow_->setObjectName("sleepAtRow");
    sleep_ = new TimeInput("sleepAt");
    s->addWidget(sleep_);
    auto *wake = card(text("Wake up at", "الإيقاظ الساعة"), "");
    wake_ = new TimeInput("wakeAt");
    wake->addWidget(wake_);
    auto *repeat = card(text("Repeat", "التكرار"), "");
    repeatRow_ = repeat->parentWidget();
    auto en = QStringList{"M", "T", "W", "T", "F", "S", "S"};
    auto ar = QStringList{"إثن", "ثلا", "أرب", "خمي", "جمع", "سبت", "أحد"};
    for (int i = 0; i < 7; i++) {
        auto *d = new ToggleSwitch;
        d->setObjectName(QString("repeatDay%1").arg(i));
        auto dayName = QLocale(arabic_ ? QLocale::Arabic : QLocale::English).dayName(i + 1);
        d->setToolTip(dayName);
        d->setAccessibleName(dayName);
        days_.append(d);
        auto *day = new QVBoxLayout;
        day->setSpacing(4);
        auto *caption = label(arabic_ ? ar[i] : en[i], "muted");
        caption->setAlignment(Qt::AlignCenter);
        day->addWidget(caption);
        day->addWidget(d);
        repeat->addLayout(day);
        connect(d, &QAbstractButton::toggled, this, [this] { updateForm(); });
    }
    auto *d = card(text("Sleep duration", "مدة السكون"), "");
    duration_ = label("", "duration");
    d->addWidget(duration_);
    auto *actions = new QHBoxLayout;
    auto *save = button(text("Schedule Sleep", "تفعيل جدول السكون"), "primary");
    save->setObjectName("primary");
    save->setMinimumHeight(58);
    actions->addWidget(save, 1);
    connect(save, &QPushButton::clicked, this, &Window::schedule);
    cancelEdit_ = button(text("Cancel Editing", "إلغاء التعديل"), "cancelEditing");
    actions->addWidget(cancelEdit_);
    connect(cancelEdit_, &QPushButton::clicked, this, &Window::cancelEdit);
    auto *clear = button(text("Reset Fields", "إعادة الحقول"));
    actions->addWidget(clear);
    connect(clear, &QPushButton::clicked, this, [this] { setConfig(last_); });
    l->addLayout(actions);
    sleep_->changed = [this] { updateForm(); };
    wake_->changed = [this] { updateForm(); };
    return w;
}
QWidget *Window::makeDashboard() {
    auto *w = new QWidget;
    auto *l = new QVBoxLayout(w);
    l->setContentsMargins(0, 0, 0, 0);
    badge_ = label("", "badge");
    l->addWidget(badge_, 0, Qt::AlignLeft);
    l->addStretch();
    auto *row = new QHBoxLayout;
    auto *info = new QFrame;
    info->setProperty("role", "card");
    info->setFixedWidth(285);
    auto *il = new QVBoxLayout(info);
    il->setContentsMargins(23, 24, 23, 24);
    il->setSpacing(16);
    il->addWidget(label(text("Scheduled Trigger", "تفاصيل الجدول"), "heading"));
    summary_ = label("");
    summary_->setWordWrap(true);
    il->addWidget(summary_);
    il->addWidget(label(text("Will sleep in:", "السكون خلال:"), "muted"));
    countdown_ = label("", "heading");
    countdown_->setObjectName("willSleepIn");
    il->addWidget(countdown_);
    row->addWidget(info);
    row->addStretch();
    auto *ring = new Ring;
    auto *rl = new QVBoxLayout(ring);
    rl->setContentsMargins(38, 50, 38, 50);
    rl->addStretch();
    auto *moon = label("☾", "title");
    moon->setAlignment(Qt::AlignCenter);
    rl->addWidget(moon);
    ringText_ = label("", "heading");
    ringText_->setWordWrap(true);
    ringText_->setAlignment(Qt::AlignCenter);
    rl->addWidget(ringText_);
    rl->addStretch();
    row->addWidget(ring);
    row->addStretch();
    auto *actions = new QVBoxLayout;
    auto *edit = button(text("Edit Schedule", "تعديل الجدول"), "primary");
    actions->addWidget(edit);
    connect(edit, &QPushButton::clicked, this, &Window::beginEdit);
    pause_ = button(text("Pause", "تعليق"));
    actions->addWidget(pause_);
    connect(pause_, &QPushButton::clicked, this, [this] {
        operation(state_["status"] == "paused" ? "resume" : "pause",
                  state_["status"] == "paused" ? QJsonObject{{"replace_alarm", false}}
                                               : QJsonObject{});
    });
    auto *remove = button(text("Remove", "إلغاء الجدول"), "removeSchedule");
    actions->addWidget(remove);
    connect(remove, &QPushButton::clicked, this, &Window::removeSchedule);
    row->addLayout(actions);
    l->addLayout(row);
    l->addStretch();
    next_ = label("", "badge");
    next_->setAlignment(Qt::AlignCenter);
    next_->setWordWrap(true);
    l->addWidget(next_);
    return w;
}
QJsonObject Window::config() const {
    QJsonArray days;
    if (!now_->isChecked())
        for (int i = 0; i < days_.size(); i++)
            if (days_[i]->isChecked())
                days.append(i);
    return {{"sleep_time", sleep_->value()},
            {"wake_time", wake_->value()},
            {"now", now_->isChecked()},
            {"days", days}};
}
void Window::setConfig(QJsonObject c) {
    bool was = building_;
    building_ = true;
    sleep_->setValue(c["sleep_time"].toString());
    wake_->setValue(c["wake_time"].toString());
    now_->setChecked(c["now"].toBool());
    auto ds = c["days"].toArray();
    for (int i = 0; i < days_.size(); i++)
        days_[i]->setChecked(ds.contains(i));
    building_ = was;
    updateForm();
}
void Window::remember(QJsonObject c) {
    last_ = c;
    settings_.setValue("lastConfig", QJsonDocument(c).toJson(QJsonDocument::Compact));
    settings_.sync();
}
void Window::updateForm() {
    if (building_ || !sleepRow_)
        return;
    sleepRow_->setEnabled(!now_->isChecked());
    repeatRow_->setEnabled(!now_->isChecked());
    try {
        auto c = nextCycle(config(), QDateTime::currentSecsSinceEpoch());
        duration_->setText(remaining(c.second - c.first, arabic_, false));
    } catch (const std::exception &) {
        duration_->setText(text("Choose different times", "اختار مواعيد مختلفة"));
    }
}
void Window::switchPage(QWidget *page, bool animate) {
    if (pages_->currentWidget() == page)
        return;
    pages_->setCurrentWidget(page);
    if (!animate)
        return;
    auto *effect = new QGraphicsOpacityEffect(page);
    page->setGraphicsEffect(effect);
    auto *a = new QPropertyAnimation(effect, "opacity", effect);
    a->setDuration(280);
    a->setStartValue(0.0);
    a->setEndValue(1.0);
    a->setEasingCurve(QEasingCurve::OutCubic);
    a->start(QAbstractAnimation::DeleteWhenStopped);
}
void Window::updateDashboard() {
    if (!badge_)
        return;
    auto status = state_["status"].toString();
    auto english = QMap<QString, QString>{
        {"scheduled", "Schedule Active"}, {"paused", "Schedule Paused"},
        {"sleeping", "Entering Sleep"},   {"conflict", "RTC Conflict — Sleep Blocked"},
        {"error", "Needs Attention"},     {"idle", "Ready"}};
    auto arabic = QMap<QString, QString>{
        {"scheduled", "الجدول مفعّل"},    {"paused", "الجدول معلّق"},
        {"sleeping", "جارٍ دخول السكون"}, {"conflict", "تعارض RTC — السكون ممنوع"},
        {"error", "يحتاج مراجعة"},       {"idle", "جاهز"}};
    badge_->setText((arabic_ ? arabic : english).value(status, status));
    auto c = state_["config"].toObject();
    summary_->setText(text("Sleep at", "السكون الساعة") + "\n" + timeLabel(state_["next_sleep"]) +
                      "\n\n" + text("Wake up at", "الإيقاظ الساعة") + "\n" +
                      timeLabel(state_["next_wake"]));
    countdown_->setText(status == "scheduled" ? remaining(state_["next_sleep"].toInteger() -
                                                              QDateTime::currentSecsSinceEpoch(),
                                                          arabic_)
                                              : "—");
    ringText_->setText(
        badge_->text() + "\n\n" + text("Sleep duration", "مدة السكون") + "\n" +
        (state_["next_wake"].isDouble()
             ? remaining(state_["next_wake"].toInteger() - state_["next_sleep"].toInteger(),
                         arabic_, false)
             : "—"));
    auto *ring = static_cast<Ring *>(ringText_->parentWidget());
    auto total = state_["next_sleep"].toInteger() - state_["scheduled_at"].toInteger();
    ring->progress =
        status == "scheduled" && total > 0
            ? 1.0 - double(state_["next_sleep"].toInteger() - QDateTime::currentSecsSinceEpoch()) /
                        total
            : 0;
    ring->update();
    pause_->setText(status == "paused" ? text("Resume", "استئناف") : text("Pause", "تعليق"));
    pause_->setEnabled(status != "sleeping");
    next_->setText(state_["message"].toString().isEmpty()
                       ? text("Next action: Sleep at ", "الإجراء القادم: السكون الساعة ") +
                             timeLabel(state_["next_sleep"])
                       : state_["message"].toString());
}
void Window::applyStatus(QJsonObject fresh) {
    auto old = state_["status"].toString();
    state_ = fresh;
    if (state_["config"].isObject()) {
        if (!editing_)
            remember(state_["config"].toObject());
        if (!editing_ && pages_->currentWidget() == form_)
            switchPage(dashboard_);
    } else if (old != "idle") {
        editing_ = false;
        setConfig(last_);
        cancelEdit_->hide();
        switchPage(form_);
    }
    updateDashboard();
    if (pages_->currentWidget() == form_)
        updateForm();
}
// Synchronous refresh (used by tests and explicit calls).
void Window::refresh() {
    try {
        applyStatus(client_.status());
    } catch (const std::exception &e) {
        next_->setText(e.what());
    }
}
// Timer slot: never blocks the UI. The status query runs on a worker thread and the countdown
// keeps ticking from the last known state in between.
void Window::autoRefresh() {
    if (busy_)
        return;
    using namespace std::chrono_literals;
    if (pending_.valid()) {
        if (pending_.wait_for(0ms) == std::future_status::ready) {
            bool drop = dropPending_;
            dropPending_ = false;
            try {
                auto fresh = pending_.get();
                if (!drop)
                    applyStatus(fresh);
            } catch (const std::exception &e) {
                if (!drop)
                    next_->setText(e.what());
            }
        } else {
            updateDashboard();
        }
        return;
    }
    updateDashboard();
    auto now = QDateTime::currentSecsSinceEpoch();
    if (now - lastStatus_ >= 3) {
        lastStatus_ = now;
        pending_ = std::async(std::launch::async, [this] { return client_.status(); });
    }
}
// Runs a slow privileged call off the GUI thread while keeping the event loop (and repaint)
// alive. The window is disabled meanwhile so the user cannot start a second action.
QJsonObject Window::runBlocking(std::function<QJsonObject()> fn) {
    using namespace std::chrono_literals;
    busy_ = true;
    setEnabled(false);
    setCursor(Qt::WaitCursor);
    auto future = std::async(std::launch::async, std::move(fn));
    QEventLoop loop;
    QTimer poll;
    poll.setInterval(25);
    connect(&poll, &QTimer::timeout, &loop, [&] {
        if (future.wait_for(0ms) == std::future_status::ready)
            loop.quit();
    });
    poll.start();
    loop.exec();
    unsetCursor();
    setEnabled(true);
    busy_ = false;
    if (pending_.valid())
        dropPending_ = true; // an in-flight status read predates this change
    return future.get();
}
bool Window::operation(QString op, QJsonObject p) {
    try {
        state_ = runBlocking([&] { return client_.request(op, p, userActor("gui")); });
        updateDashboard();
        return true;
    } catch (const std::exception &e) {
        QMessageBox::warning(this, text("Schedule could not be changed", "تعذّر تغيير الجدول"),
                             QString::fromUtf8(e.what()));
        return false;
    }
}
void Window::schedule() {
    auto c = config();
    try {
        validateConfig(c);
    } catch (const std::exception &e) {
        QMessageBox::warning(this, text("Check times", "راجع المواعيد"), e.what());
        return;
    }
    bool replace = false;
    try {
        auto live = runBlocking([&] { return client_.status(); });
        if (!live["actual_alarm"].isNull() && live["actual_alarm"] != live["expected_alarm"]) {
            if (QMessageBox::question(
                    this, text("Replace external RTC alarm?", "استبدال منبّه RTC خارجي؟"),
                    text("Another program set a wake alarm. Replace it with this schedule?",
                         "برنامج آخر ضبط منبّه إيقاظ. هل تريد استبداله بهذا الجدول؟"),
                    QMessageBox::Yes | QMessageBox::Cancel,
                    QMessageBox::Cancel) != QMessageBox::Yes)
                return;
            replace = true;
        }
    } catch (const std::exception &e) {
        QMessageBox::warning(this, "RTC", e.what());
        return;
    }
    if (operation("schedule", {{"config", c}, {"replace_alarm", replace}})) {
        remember(c);
        editing_ = false;
        cancelEdit_->hide();
        switchPage(dashboard_);
    }
}
void Window::beginEdit() {
    snapshot_ = last_;
    editing_ = true;
    if (state_["config"].isObject())
        setConfig(state_["config"].toObject());
    cancelEdit_->show();
    switchPage(form_);
}
void Window::cancelEdit() {
    editing_ = false;
    setConfig(snapshot_.isEmpty() ? last_ : snapshot_);
    cancelEdit_->hide();
    switchPage(state_["config"].isObject() ? dashboard_ : form_);
}
void Window::removeSchedule() {
    if (state_["config"].isObject())
        remember(state_["config"].toObject());
    if (operation("cancel")) {
        editing_ = false;
        setConfig(last_);
        cancelEdit_->hide();
        switchPage(form_);
    }
}
void Window::logsDialog() {
    QDialog d(this);
    d.setWindowTitle(text("Activity Logs", "سجل النشاط"));
    d.resize(840, 540);
    auto *l = new QVBoxLayout(&d);
    l->addWidget(label(
        text("Agent/model labels are self-declared; OS UID is recorded separately.",
             "أسماء الـagent والموديل بيانات يقدّمها صاحب الطلب؛ مستخدم النظام يُسجّل بشكل منفصل."),
        "muted"));
    auto *body = new QTextEdit;
    body->setReadOnly(true);
    l->addWidget(body);
    auto *b = button(text("Refresh", "تحديث"));
    l->addWidget(b);
    auto load = [&] {
        try {
            body->setPlainText(
                QString::fromUtf8(QJsonDocument(client_.logs()).toJson(QJsonDocument::Indented)));
        } catch (const std::exception &e) {
            body->setPlainText(e.what());
        }
    };
    connect(b, &QPushButton::clicked, &d, load);
    load();
    d.exec();
}
// Runs rtc-sleeper-remote without blocking the event loop. When `blocker` is given it is
// disabled meanwhile; pass nullptr for silent background refreshes that must not flicker.
QJsonObject Window::remoteRequest(QWidget *blocker, const QString &op, const QString &id, const QJsonObject &input) {
    auto executable = QStandardPaths::findExecutable("rtc-sleeper-remote");
    if (executable.isEmpty())
        executable = QDir::homePath() + "/.local/bin/rtc-sleeper-remote";
    QProcess p;
    QStringList arguments{op};
    if (!id.isEmpty())
        arguments << id;
    QEventLoop loop;
    QTimer timeout;
    timeout.setSingleShot(true);
    QObject::connect(&p, &QProcess::finished, &loop, &QEventLoop::quit);
    QObject::connect(&p, &QProcess::errorOccurred, &loop, &QEventLoop::quit);
    QObject::connect(&timeout, &QTimer::timeout, &loop, &QEventLoop::quit);
    if (blocker)
        blocker->setEnabled(false);
    p.start(executable, arguments);
    if (!input.isEmpty()) {
        // Administrative credentials travel over stdin, never process arguments.
        p.write(QJsonDocument(input).toJson(QJsonDocument::Compact));
        p.closeWriteChannel();
    }
    if (p.state() != QProcess::NotRunning) {
        timeout.start(31000);
        loop.exec();
    }
    if (blocker)
        blocker->setEnabled(true);
    if (p.state() != QProcess::NotRunning) {
        p.kill();
        p.waitForFinished();
        throw std::runtime_error("The remote service did not answer in time. It may be busy; try again.");
    }
    if (p.error() == QProcess::FailedToStart)
        throw std::runtime_error("Install/start the remote service: bash scripts/install-remote.sh");
    auto bytes = p.readAllStandardOutput();
    if (p.exitCode() != 0)
        throw std::runtime_error(p.readAllStandardError().toStdString());
    auto result = QJsonDocument::fromJson(bytes);
    if (!result.isObject())
        throw std::runtime_error("Invalid response from remote service");
    return result.object();
}
void Window::remoteDialog() {
    QDialog d(this);
    d.setWindowTitle(text("Remote Control · Android", "التحكم عن بعد · أندرويد"));
    d.resize(720, 830);
    auto *l = new QVBoxLayout(&d);
    auto *status = label("", "muted");
    status->setWordWrap(true);
    l->addWidget(status);
    auto *phoneSetup = button(text("Phone Sign-in setup", "إعداد تسجيل دخول الهاتف"));
    l->addWidget(phoneSetup);
    auto *generate = button(text("Show QR / pairing phrase", "عرض QR / عبارة الاقتران"), "primary");
    l->addWidget(generate);
    auto *qr = new QLabel;
    qr->setAlignment(Qt::AlignCenter);
    l->addWidget(qr);
    auto *phrase = new QTextEdit;
    phrase->setReadOnly(true);
    phrase->setFont(QFontDatabase::systemFont(QFontDatabase::FixedFont));
    phrase->setMinimumHeight(140);
    phrase->setMaximumHeight(170);
    l->addWidget(phrase);
    auto *copy = button(text("Copy phrase", "نسخ العبارة"));
    copy->setEnabled(false);
    l->addWidget(copy);
    auto *codeInfo = label("", "muted");
    codeInfo->setWordWrap(true);
    l->addWidget(codeInfo);
    auto *instructions =
        label(text("Scan this QR or enter the phrase on the phone. The code is valid for 15 minutes and pairs one phone only. Each new phone needs Allow selected below before controlling this laptop.",
                   "امسح QR أو أدخل العبارة على الهاتف. الكود صالح 15 دقيقة ويقترن به هاتف واحد فقط. لازم تسمح لكل هاتف جديد من القائمة بالأسفل."),
              "muted");
    instructions->setWordWrap(true);
    l->addWidget(instructions);
    auto *refresh = button(text("Refresh connection", "تحديث الاتصال"));
    l->addWidget(refresh);
    auto *accessRow = new QHBoxLayout;
    auto *accessLabel = label(text("Remote access", "السماح بالتحكم عن بعد"));
    auto *enabled = new ToggleSwitch;
    enabled->setAccessibleName(text("Allow remote access", "السماح بالتحكم عن بعد"));
    accessRow->addWidget(accessLabel);
    accessRow->addStretch();
    accessRow->addWidget(enabled);
    l->addLayout(accessRow);
    auto *deviceHeading = label(text("Paired devices", "الأجهزة المقترنة"), "heading");
    l->addWidget(deviceHeading);
    auto *devices = new QListWidget;
    devices->setMinimumHeight(90);
    l->addWidget(devices);
    auto *permissions = new QHBoxLayout;
    auto *allow = button(text("Allow selected", "السماح للجهاز المحدد"));
    auto *block = button(text("Block selected", "منع الجهاز المحدد"));
    auto *remove = button(text("Remove selected", "حذف الجهاز المحدد"));
    auto *regenerate = button(text("Regenerate pairing code", "تغيير كود الاقتران"));
    permissions->addWidget(allow);
    permissions->addWidget(block);
    permissions->addWidget(remove);
    permissions->addWidget(regenerate);
    l->addLayout(permissions);
    auto *revoke = button(text("Revoke all paired phones", "إلغاء صلاحية كل الهواتف"));
    l->addWidget(revoke);
    QString currentPhrase;
    qint64 codeExpires = 0;
    bool inRequest = false;
    auto request = [&](const QString &op, const QString &id = QString(), const QJsonObject &input = QJsonObject(), QWidget *blocker = nullptr) {
        struct Guard {
            bool &flag;
            explicit Guard(bool &f) : flag(f) { flag = true; }
            ~Guard() { flag = false; }
        } guard(inRequest);
        auto result = remoteRequest(blocker ? blocker : &d, op, id, input);
        if (result["enrollment_revoke_pending"].toBool()) {
            codeInfo->setText(text("Laptop access was updated, but the previous Tailscale device key could not be revoked online. It expires within 15 minutes and does not grant app control.",
                                  "تم تحديث صلاحية التحكم على اللابتوب، لكن تعذر إلغاء مفتاح جهاز Tailscale عبر الإنترنت. ينتهي خلال 15 دقيقة ولا يمنح التحكم في التطبيق."));
        }
        return result;
    };
    auto update = [&] {
        try {
            auto s = request("status");
            bool ready = s["BackendState"] == "Running";
            status->setText(
                ready ? text("Private network connected. A pairing code lasts 15 minutes and pairs one phone. "
                             "Compare the device ID with the one shown on the phone before choosing Allow.",
                             "الشبكة الخاصة متصلة. كود الاقتران صالح 15 دقيقة ويقترن به هاتف واحد. "
                             "قارن رقم الجهاز بالظاهر على الهاتف قبل الضغط على السماح.")
                      : text("Not signed in to Tailscale. Open Settings > Private network to sign in "
                             "with the same account used in the Android app.",
                             "غير مسجّل الدخول في Tailscale. افتح الإعدادات > الشبكة الخاصة وسجّل بنفس "
                             "الحساب المستخدم في تطبيق أندرويد."));
            generate->setEnabled(ready);
            regenerate->setEnabled(ready);
            auto access = request("devices");
            auto provisioning = request("provisioning");
            if (!provisioning["error"].isNull()) status->setText(provisioning["error"].toString());
            if (ready && !provisioning["ready"].toBool()) {
                status->setText(status->text() + text(" Set up Phone Sign-in here to let the phone connect without entering an email.",
                    " جهّز تسجيل دخول الهاتف هنا ليتم الاتصال بدون إدخال الإيميل على الموبايل."));
            }
            enabled->setChecked(access["enabled"].toBool());
            accessLabel->setText(access["enabled"].toBool() ? text("Remote access: ON", "التحكم عن بعد: مفعّل") : text("Remote access: OFF", "التحكم عن بعد: متوقف"));
            deviceHeading->setText(access["devices"].toArray().isEmpty() ? text("Paired devices — none yet", "الأجهزة المقترنة — لا يوجد بعد") : text("Paired devices", "الأجهزة المقترنة"));
            QString selected = devices->currentItem() ? devices->currentItem()->data(Qt::UserRole).toString() : QString();
            devices->clear();
            for (const auto &v : access["devices"].toArray()) {
                auto device = v.toObject();
                auto *item = new QListWidgetItem(device["name"].toString() + " · " + (device["allowed"].toBool() ? text("Allowed", "مسموح") : text("Blocked", "ممنوع")) + " · " + device["id"].toString(), devices);
                item->setData(Qt::UserRole, device["id"].toString());
                if (device["id"].toString()==selected) devices->setCurrentItem(item);
            }
        } catch (const std::exception &e) {
            status->setText(e.what());
            generate->setEnabled(false);
        }
    };
    connect(refresh, &QPushButton::clicked, &d, update);
    connect(enabled, &QAbstractButton::clicked, &d, [&] {
        try { request(enabled->isChecked() ? "enable" : "disable"); update(); }
        catch (const std::exception &e) {status->setText(e.what());}
    });
    auto changeAccess = [&](const QString &op) {
        if (!devices->currentItem()) return;
        try {request(op, devices->currentItem()->data(Qt::UserRole).toString()); update();}
        catch (const std::exception &e) {status->setText(e.what());}
    };
    connect(allow, &QPushButton::clicked, &d, [&] {changeAccess("allow");});
    connect(block, &QPushButton::clicked, &d, [&] {changeAccess("block");});
    connect(remove, &QPushButton::clicked, &d, [&] {changeAccess("remove");});
    auto clearCode = [&] {
        qr->clear();
        phrase->clear();
        currentPhrase.clear();
        codeExpires = 0;
        codeInfo->clear();
        copy->setEnabled(false);
    };
    auto showPairing = [&](const QString &op) {
        try {
            auto ticket = request(op);
            instructions->setText(ticket["enrollment"].toBool()
                ? text("Scan this QR or paste all the words on the phone. It signs in to Tailscale and pairs automatically, without entering an email. The sign-in code lasts 15 minutes and registers one phone. Then choose Allow selected below. If your tailnet requires device approval, also approve the phone in Tailscale on the laptop.",
                       "امسح QR أو الصق كل الكلمات على الهاتف. يتم تسجيل Tailscale والاقتران تلقائيًا بدون إدخال الإيميل. كود الدخول صالح 15 دقيقة ويسجل هاتفًا واحدًا. بعدها اضغط السماح للجهاز المحدد. لو شبكتك تتطلب موافقة Tailscale، وافق على الهاتف من موقع Tailscale على اللابتوب أيضًا.")
                : text("Legacy pairing code: sign in to Tailscale on the phone first, then scan or enter these 24 words. To skip phone email sign-in, use Phone Sign-in setup here. This code lasts 15 minutes and pairs one phone. Approve the phone below before control is allowed.",
                       "كود اقتران قديم: سجّل Tailscale على الهاتف أولًا، ثم امسح QR أو أدخل الـ24 كلمة. لتسجيل الهاتف بدون الإيميل استخدم إعداد تسجيل دخول الهاتف هنا. الكود صالح 15 دقيقة ويقترن به هاتف واحد. وافق على الهاتف بالأسفل للسماح بالتحكم."));
            QPixmap image;
            image.loadFromData(QByteArray::fromBase64(ticket["qr_png"].toString().toUtf8()), "PNG");
            qr->setPixmap(image.scaled(220, 220, Qt::KeepAspectRatio, Qt::FastTransformation));
            currentPhrase = ticket["phrase"].toString();
            // Numbered, four per line. The first words are the same for every code from this
            // laptop (they encode the format and its network address); the rest are random.
            QStringList lines, row;
            int n = 0;
            for (const auto &w : currentPhrase.split(' ', Qt::SkipEmptyParts)) {
                row << QString("%1. %2").arg(++n, 2).arg(w, -9);
                if (row.size() == 4) {
                    lines << row.join("  ");
                    row.clear();
                }
            }
            if (!row.isEmpty())
                lines << row.join("  ");
            phrase->setPlainText(lines.join('\n'));
            codeExpires = ticket["expires"].toInteger();
            copy->setEnabled(true);
            codeInfo->setText(
                text("Created ", "أُنشئ ") + QDateTime::currentDateTime().toString("HH:mm:ss") +
                text(" · expires ", " · ينتهي ") +
                QDateTime::fromSecsSinceEpoch(codeExpires).toString("HH:mm:ss") +
                (op == "regenerate" ? text(" · the previous code no longer works.", " · الكود السابق لم يعد يعمل.")
                                    : QString()));
        } catch (const std::exception &e) {
            status->setText(e.what());
        }
    };
    connect(copy, &QPushButton::clicked, &d, [&] {
        if (currentPhrase.isEmpty())
            return;
        auto copied = currentPhrase;
        QGuiApplication::clipboard()->setText(copied);
        copy->setText(text("Copied (clears in 60 s)", "تم النسخ (يُمسح بعد 60 ثانية)"));
        QTimer::singleShot(2500, &d, [&] { copy->setText(text("Copy phrase", "نسخ العبارة")); });
        // The code is a credential: do not leave it on the clipboard.
        QTimer::singleShot(60000, qApp, [copied] {
            auto *clipboard = QGuiApplication::clipboard();
            if (clipboard->text() == copied)
                clipboard->clear();
        });
    });
    connect(generate, &QPushButton::clicked, &d, [&] {showPairing("pair");});
    connect(regenerate, &QPushButton::clicked, &d, [&] {showPairing("regenerate");});
    connect(phoneSetup, &QPushButton::clicked, &d, [&] {
        QDialog setup(&d);
        setup.setWindowTitle(text("Phone Sign-in", "تسجيل دخول الهاتف"));
        setup.resize(560, 460);
        auto *layout = new QVBoxLayout(&setup);
        auto *explanation = label(text(
            "One-time laptop setup: create a Tailscale OAuth client with auth_keys write permission and a phone device tag. Allow that tag to reach this laptop on TCP port 48187 in your tailnet policy. Credentials stay on this laptop; QR codes contain only short-lived device keys. Existing phone permissions are preserved.",
            "إعداد مرة واحدة على اللابتوب: أنشئ OAuth client في Tailscale بصلاحية كتابة auth_keys وtag لأجهزة الهاتف. اسمح لهذا الـtag بالوصول للابتوب على منفذ TCP رقم 48187 في سياسة الشبكة. بيانات التفويض تبقى على اللابتوب؛ الـQR يحمل مفتاح جهاز قصير الصلاحية فقط. صلاحيات الهواتف الموجودة تظل محفوظة."), "muted");
        explanation->setWordWrap(true);
        layout->addWidget(explanation);
        auto *help = button(text("Open Tailscale setup instructions", "فتح تعليمات إعداد Tailscale"));
        layout->addWidget(help);
        connect(help, &QPushButton::clicked, &setup, [] { QDesktopServices::openUrl(QUrl("https://tailscale.com/docs/features/oauth-clients")); });
        auto *clientID = new QLineEdit;
        auto *clientSecret = new QLineEdit;
        clientSecret->setEchoMode(QLineEdit::Password);
        auto *tags = new QLineEdit("tag:rtc-phone");
        layout->addWidget(label(text("OAuth client ID", "معرّف OAuth client")));
        layout->addWidget(clientID);
        layout->addWidget(label(text("OAuth client secret (stored only on this laptop)", "سر OAuth client (يُحفظ على اللابتوب فقط)")));
        layout->addWidget(clientSecret);
        layout->addWidget(label(text("Device tags, separated by commas", "وسوم الأجهزة، مفصولة بفواصل")));
        layout->addWidget(tags);
        auto *feedback = label("", "muted");
        feedback->setWordWrap(true);
        layout->addWidget(feedback);
        try {
            auto existing = request("provisioning");
            if (existing["configured"].toBool()) {
                feedback->setText(text("Configured for ", "مُعدّ للشبكة ") + existing["tailnet"].toString());
                QStringList currentTags;
                for (const auto &tag : existing["tags"].toArray()) currentTags << tag.toString();
                tags->setText(currentTags.join(", "));
            }
        } catch (const std::exception &e) { feedback->setText(e.what()); }
        auto *actions = new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Cancel);
        layout->addWidget(actions);
        auto *forget = button(text("Remove phone sign-in authorization", "حذف تفويض تسجيل دخول الهاتف"));
        layout->addWidget(forget);
        connect(actions, &QDialogButtonBox::rejected, &setup, &QDialog::reject);
        connect(actions, &QDialogButtonBox::accepted, &setup, [&] {
            QJsonArray deviceTags;
            for (const auto &tag : tags->text().split(',', Qt::SkipEmptyParts)) deviceTags.append(tag.trimmed());
            QJsonObject input{{"client_id",clientID->text().trimmed()}, {"client_secret",clientSecret->text().trimmed()}, {"tags",deviceTags}};
            try {
                request("configure-provisioning", QString(), input, &setup);
                clientSecret->clear();
                setup.accept();
                clearCode();
                update();
                showPairing("pair");
            } catch (const std::exception &e) { feedback->setText(e.what()); }
        });
        connect(forget, &QPushButton::clicked, &setup, [&] {
            try {
                auto result = request("forget-provisioning");
                clearCode();
                clientSecret->clear();
                feedback->setText(result["enrollment_revoke_pending"].toBool()
                    ? text("Local authorization removed. The previous device key could not be revoked online; it expires within 15 minutes. Existing phone permissions are unchanged.", "تم حذف التفويض المحلي. تعذر إلغاء مفتاح الجهاز على Tailscale؛ ينتهي خلال 15 دقيقة. صلاحيات الهواتف الموجودة لم تتغير.")
                    : text("Phone sign-in authorization removed. Existing phones keep their access.", "تم حذف تفويض تسجيل دخول الهاتف. الهواتف الموجودة تحتفظ بصلاحياتها."));
                update();
            } catch (const std::exception &e) { feedback->setText(e.what()); }
        });
        setup.exec();
    });
    connect(revoke, &QPushButton::clicked, &d, [&] {
        if (QMessageBox::question(&d, text("Revoke phones?", "إلغاء صلاحية الهواتف؟"),
                                  text("All paired phones will need a new pairing code.",
                                       "كل الهواتف ستحتاج كود اقتران جديد.")) != QMessageBox::Yes)
            return;
        try {
            request("revoke");
            clearCode();
            status->setText(text("Phone access revoked.", "تم إلغاء صلاحية الهواتف."));
        } catch (const std::exception &e) {
            status->setText(e.what());
        }
    });
    update();
    if (generate->isEnabled()) showPairing("pair");
    QTimer refreshDevices;
    connect(&refreshDevices, &QTimer::timeout, &d, [&] {
        if (inRequest)
            return;
        update();
        if (codeExpires && QDateTime::currentSecsSinceEpoch() >= codeExpires) {
            clearCode();
            codeInfo->setText(text("The pairing code expired. Press Show QR / pairing phrase for a new one.",
                                   "انتهى الكود. اضغط عرض QR / عبارة الاقتران للحصول على كود جديد."));
        }
    });
    refreshDevices.start(5000);
    d.exec();
}
void Window::settingsDialog() {
    QDialog d(this);
    d.setWindowTitle(text("Settings", "الإعدادات"));
    d.setFixedSize(440, 500);
    auto *l = new QVBoxLayout(&d);
    l->setContentsMargins(24, 24, 24, 24);
    l->addWidget(label(text("Language", "اللغة"), "heading"));
    auto *lang = new QComboBox;
    lang->addItems({"English", "العربية"});
    lang->setCurrentIndex(arabic_ ? 1 : 0);
    l->addWidget(lang);
    l->addWidget(label(text("Private network (Tailscale)", "الشبكة الخاصة (Tailscale)"), "heading"));
    auto *netStatus = label("", "muted");
    netStatus->setWordWrap(true);
    l->addWidget(netStatus);
    auto *account = button(text("Sign in", "تسجيل الدخول"));
    l->addWidget(account);
    QString loginUrl, openedUrl;
    bool signedIn = false, netBusy = false, openWhenReady = false;
    // quiet=true: background refresh that never disables the dialog (no flicker).
    auto refreshNetwork = [&](bool quiet) {
        if (netBusy)
            return;
        netBusy = true;
        try {
            auto st = remoteRequest(quiet ? nullptr : &d, "status");
            loginUrl = st["AuthURL"].toString();
            auto backend = st["BackendState"].toString();
            signedIn = backend == "Running";
            // The sign-in link can arrive a moment after the request: open it once it does.
            if (openWhenReady && loginUrl.startsWith("https://login.tailscale.com/") &&
                loginUrl != openedUrl) {
                openedUrl = loginUrl;
                openWhenReady = false;
                QDesktopServices::openUrl(QUrl(loginUrl));
            }
            QString who;
            auto self = st["Self"].toObject();
            auto user = st["User"].toObject()[QString::number(self["UserID"].toInteger())].toObject();
            if (!user["LoginName"].toString().isEmpty())
                who = user["LoginName"].toString();
            if (signedIn)
                netStatus->setText(who.isEmpty() ? text("Signed in.", "مسجّل الدخول.")
                                                 : text("Signed in as ", "مسجّل الدخول باسم ") + who);
            else if (backend == "NeedsLogin" && loginUrl.isEmpty())
                netStatus->setText(text("Not signed in.", "غير مسجّل الدخول."));
            else if (!loginUrl.isEmpty())
                netStatus->setText(text("Waiting for you to finish signing in in the browser.",
                                        "بانتظار إتمام تسجيل الدخول في المتصفح."));
            else
                netStatus->setText(text("Private network: ", "الشبكة الخاصة: ") + backend);
            account->setText(signedIn ? text("Sign out", "تسجيل الخروج") : text("Sign in", "تسجيل الدخول"));
            account->setEnabled(true);
        } catch (const std::exception &e) {
            netStatus->setText(e.what());
            account->setEnabled(false);
        }
        netBusy = false;
    };
    connect(account, &QPushButton::clicked, &d, [&] {
        if (netBusy)
            return;
        try {
            if (signedIn) {
                if (QMessageBox::question(
                        &d, text("Sign out?", "تسجيل الخروج؟"),
                        text("This laptop will leave your Tailscale network and every paired phone will be "
                             "cleared. You can sign in with a different account afterwards.",
                             "سيخرج هذا الكمبيوتر من شبكة Tailscale وسيتم مسح كل الهواتف المقترنة. "
                             "يمكنك تسجيل الدخول بحساب مختلف بعد ذلك.")) != QMessageBox::Yes)
                    return;
                netBusy = true;
                remoteRequest(&d, "logout");
                netBusy = false;
                netStatus->setText(text("Signed out. Press Sign in to use another account.",
                                        "تم تسجيل الخروج. اضغط تسجيل الدخول لاستخدام حساب آخر."));
                refreshNetwork(false);
                return;
            }
            netBusy = true;
            remoteRequest(&d, "login");
            netBusy = false;
            openWhenReady = true;
            refreshNetwork(false);
        } catch (const std::exception &e) {
            netBusy = false;
            netStatus->setText(e.what());
        }
    });
    QTimer netTimer;
    netTimer.setInterval(3000);
    connect(&netTimer, &QTimer::timeout, &d, [&] { refreshNetwork(true); });
    refreshNetwork(false);
    netTimer.start();
    auto *logs = button(text("Activity Logs", "سجل النشاط"));
    l->addWidget(logs);
    connect(logs, &QPushButton::clicked, this, &Window::logsDialog);
    auto *remote = button(text("Remote Control · Android", "التحكم عن بعد · أندرويد"));
    l->addWidget(remote);
    connect(remote, &QPushButton::clicked, this, &Window::remoteDialog);
    auto *close = new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Cancel);
    l->addWidget(close);
    connect(close, &QDialogButtonBox::accepted, &d, &QDialog::accept);
    connect(close, &QDialogButtonBox::rejected, &d, &QDialog::reject);
    if (d.exec() == QDialog::Accepted && arabic_ != (lang->currentIndex() == 1)) {
        auto draft = config();
        arabic_ = lang->currentIndex() == 1;
        settings_.setValue("language", arabic_ ? "ar" : "en");
        build();
        if (editing_ || !state_["config"].isObject())
            setConfig(draft);
    }
}
} // namespace Sleeper
