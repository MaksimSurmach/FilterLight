# FilterLight Core: ошибки, здоровье, уведомления, состояние, настройки, тесты

- Статус: **на утверждение**.
- Дополняет [core.md](core.md).
- Собрано из двух независимых черновиков: Claude и Астра (Codex gpt-6.3-astra). Где мнения разошлись — пункт **[R#]** в §9.

Речь о том, что входит в **ядро**: модели данных, правила, обработчики. Дизайн UI здесь не обсуждается.

---

## 1. Модель ошибок

### 1.1. Пять классов. Не всё, что «не сработало», — ошибка

| Класс | Примеры | Куда пишется | Пользователь видит |
|---|---|---|---|
| **A. Бизнес-исход** (штатно) | Событие отброшено: чужой процесс, нет игры, склеено, условие ложно, опоздало, вытеснено | Трасса прогона + счётчики причин | Только в журнале событий UI («почему не загорелось») |
| **B. Операционная ошибка** (временная, может пройти сама) | Нет сети, HA вернул 502, лампа не отвечает, `Client.txt` пропал, Cloud Files отключился | **Problem** с жизненным циклом | Значок в UI, цвет трея. Toast — по политике §2 |
| **C. Ошибка конфигурации** (сама не пройдёт, нужен пользователь) | HA 401 (токен), Tuya неверный ключ, пайплайн ссылается на удалённую цель, битый конфиг, звуковой файл не того формата | **Problem** с кнопкой «Исправить» | Значок + toast один раз + подсветка в настройках |
| **D. Фатальная** (ядро не может работать) | Несовпадение ABI DLL, ядро упало (`faulted`), нельзя записать ни один конфиг, ни один источник не работает | **Problem** `fatal` | Модальное окно хоста (или текст в окне) + красный трей |
| **E. Внутренний баг** (нарушен инвариант) | Цель «занята» без активного запуска, `seq` пошёл назад | **Problem** `internal` + подробный лог | «Внутренняя ошибка, скопируйте отчёт». Ядро не падает, а сбрасывает затронутое состояние |

### 1.2. Запись Problem (единый реестр проблем в ядре)

```rust
struct Problem {
    key: ProblemKey,            // (code, subject) — дедупликация: одна активная запись на пару
    code: ProblemCode,          // enum: TargetUnreachable, TargetAuthFailed, ConfigCorrupt, SourceDown, ...
    class: Class,               // B | C | D | E
    severity: Severity,         // Info | Warning | Error | Fatal
    subject: Subject,           // Core | Host | Config | Source{id,game} | Game{id} | Filter{game} | Target{id} | Pipeline{id}
    params: Map<String, Value>, // для текста: {"status": 401, "url": "http://ha.local:8123"}
    first_seen: Time, last_seen: Time, count: u32,
    state: Active | Resolved{at} | Acknowledged{at}, // Ack = пользователь нажал «понял», не напоминать до изменения
    fix: Option<FixAction>,     // OpenSettings{path} | Retry | RunProbe | EnableService | ReselectFilter | ...
    retry: RetryInfo,           // retryable, next_attempt_at
    impact: Vec<PipelineId>,    // какие пайплайны из-за этого не работают — главное для пользователя
}
```

- **Проблема снимается сама** (`Resolved`), когда условие ушло: health снова `ok`, конфиг исправлен. Пользователь ничего не закрывает руками.
- **Тексты не в ядре.** Ядро отдаёт `code + params`, UI и хост переводят (ru/en).
- **`impact` считается ядром:** цель `lamp1` недоступна → пайплайны, которые в неё пишут, помечаются «частично работает» или «не работает».

### 1.3. Как каждый слой превращает свои сбои в эту модель

| Слой | Сбой | Класс → код |
|---|---|---|
| FFI (вход) | Невалидный JSON, неизвестный метод, слишком большое сообщение | Ответ-ошибка вызывающему + счётчик. При ≥ 10 за минуту → E `HostProtocolErrors` (баг хоста) |
| Источник (сообщение хоста `source.status`) | Cloud Files отвалился, sync root удалён, `Client.txt` пропал или нечитаем | B `SourceDown{source, game, reason}` |
| Сессия игры | Игра запущена, но 10 мин на карте без событий фильтра | B Warning `NoFilterEvents` (эвристика, отключаемая) |
| Фильтр | В ini игры выбран не наш фильтр / наш не загрузился / громкость фильтра 0 | C `FilterNotSelected` / `FilterLoadFailed` / Warning `FilterVolumeZero` |
| Стадии пайплайна | Условие ссылается на неизвестное поле контекста | C при компиляции. В рантайме стадия не может «упасть», она чистая |
| Арбитр | Нарушен инвариант | E, сброс арбитра этой цели |
| Плагин | `PluginError::{Config, Auth, Unavailable, Rejected, Timeout, Bug}` | Config/Auth → C. Unavailable/Timeout → B (после порога §3). Rejected → B Warning. Bug/panic → E + перезапуск подключения |
| Конфиг | Нет файла / битый / версия новее нашей / запись не удалась | §5.2 |
| Веб-сервер | Ни один порт не занялся | B Error `UiUnavailable` (ядро работает, хост предлагает «Открыть в браузере» позже) |
| Ядро | Паника, перехваченная на FFI | D `CoreFaulted` |

---

## 2. Уведомления: модалка, toast, трей, значок

**Ядро решает, ЧТО и КОГДА сообщить.** Хост решает, КАК это показать средствами ОС. Ядро шлёт хосту `notify {problemKey, level, title_key, params, actions}` и `tray {level, tooltip_key, params}`.

| Ситуация | Модальное окно | Toast ОС | Трей | Значок в UI |
|---|---|---|---|---|
| D: не можем запуститься (ABI, ядро не создалось) | **Да** (нативный `MessageBox` хоста, т. к. UI может не быть) | — | красный | — |
| D: ядро упало во время работы | Нет (не прерываем игру) | Да | красный | да |
| C: нужен пользователь (токен, ключ, фильтр не выбран) | Нет | **Да, один раз** на проблему | жёлтый / красный, если весь функционал стоит | да + «Исправить» |
| B: временная, держится дольше порога (лампа недоступна > 60 с) | Нет | Да, один раз; повтор только после `Resolved` → снова `Active` | жёлтый | да |
| B: короткие сбои (1–2 неудачных вызова) | Нет | Нет | — | только счётчик |
| A: бизнес-исходы | Нет | Нет | — | журнал событий |
| Проблема ушла | Нет | Тихий toast «восстановлено», если о ней был toast | обновляется | исчезает |

**Правила:**
- **Во время игры** (игра — активное полноэкранное окно, хост сообщает `foreground {game}`) toast не показываем, копим. Покажем, когда игра свернётся или закроется. Исключение — D (и то без модалки). Настройка `notifications.quietWhileGaming = true`.
- **Ограничение частоты:** не больше 3 toast за 10 минут. Остальное сворачивается в один: «Ещё 4 проблемы — откройте FilterLight».
- **Цвет трея** = худшая активная непогашенная проблема с учётом `impact`. Проблема, из-за которой ни один пайплайн не пострадал, даёт максимум жёлтый.
- **Подтверждённая проблема** (`Acknowledged`) не красит трей в красный и не шлёт toast, пока не изменится (`count` вырос на порядок или поменялись `params`).

### 2.1. Если не поднялось ничего, кроме хоста

| Сбой при старте | Кто ловит | Что видит пользователь |
|---|---|---|
| Нет DLL ядра / не та ABI | Хост | `MessageBox`: «Установка повреждена» + путь к логу, выход |
| `fl_core_create` упал | Хост | `MessageBox` + «Скопировать отчёт», выход |
| Нет WebView2 Runtime | Хост | Трей работает. «Открыть» запускает браузер по адресу + подсказка поставить WebView2 |
| Веб-сервер не поднялся | Ядро → хост | Трей жёлтый, пункт меню «Повторить запуск интерфейса». Пайплайны работают |
| Конфиг не прочитался совсем (нет прав на `%APPDATA%`) | Ядро → хост | Работа на конфиге по умолчанию в памяти, красный трей, `MessageBox` один раз: «Настройки не сохраняются» |

---

## 3. Здоровье (health)

### 3.1. Состояние компонента

```rust
struct Health {
    status: Unknown | Starting | Ok | Degraded | Down | Disabled,
    since: Time, last_ok: Option<Time>, last_check: Option<Time>,
    reason: Option<ProblemCode>, detail: Option<String>,
    next_probe_at: Option<Time>,
    passive: PassiveStats,      // успехи/ошибки подряд, p50/p95 задержки за 5 мин
}
```

Компоненты: `core`, `host`, `ui-server`, `network`, `source:filterSound:{game}`, `source:clientLog:{game}`, `game:{id}`, `filter:{game}`, `target:{id}`.

Здоровье пайплайна **вычисляется** из здоровья того, от чего он зависит: источник его игры, его цели, валидность.

### 3.2. Пассивные и активные проверки

- **Пассивные** (бесплатные) — по результатам настоящей работы:
  - 1 ошибка → `Degraded`;
  - `failThreshold` подряд (по умолчанию 3) → `Down` + проблема;
  - первый успех → `Ok`, проблема `Resolved`.
- **Активные пробы** (`plugin.health()`):
  - в покое — раз в `healthIntervalS` (по умолчанию 120 с);
  - в состоянии `Down` — 10 с, 20 с, 40 с… до 5 мин;
  - внеочередная проба — по событиям хоста `network.changed`, `power.resumed` (выход из сна), `session.unlocked` и при сохранении настроек цели;
  - перед началом игры (`game.started`) — проба всех целей, чтобы узнать о проблеме **до** первого дропа.
- **Сеть.** Хост сообщает `network {online, kind}`. Если сети нет, сетевые цели получают `Down(reason: Offline)` **одной** проблемой `NetworkOffline` вместо N отдельных, и пробы молчат до `online`.

### 3.3. Проверки по типам целей

| Плагин | Активная проба | Нюанс |
|---|---|---|
| **Home Assistant** | `GET /api/` с токеном → 200 `{"message":"API running."}`. 401 → C `TargetAuthFailed` | Ответ не 200 при перезапуске HA → B, не C |
| **Webhook** | Настраивается: `none` (по умолчанию — у многих вебхуков нет проверки) / `tcp` (TCP-подключение к хосту:порту) / `http` (`HEAD` или `GET` на отдельный URL) | **Таймаут ≠ «не доставлено»**: получатель мог обработать. Повтор вебхука только при явном `retryOnTimeout` |
| **MQTT** | Состояние постоянного подключения + PINGREQ | Брокер недоступен → переподключение с паузой. Публикации в это время → `Expired`, не копятся |
| **Tuya** | Постоянное подключение + heartbeat протокола. Проба = запрос статуса DPS | Устройство держит 1–2 подключения: если отказ «занято» → C `TargetBusyByOtherClient` с подсказкой. Смена IP → UDP-поиск по `deviceId` |

### 3.4. Игра и наш фильтр — без доступа к файлам игры

- **Игра запущена:** сессии `game.started` / `game.exited` от хоста (§6 core.md).
- **Выбран наш фильтр.** Хост отдаёт сырой текст **пользовательского** ini игры (`Documents\My Games\…\production_Config.ini`, у PoE2 — `poe2_production_Config.ini`) при старте и при изменении файла. Ядро разбирает:
  - `item_filter=<имя>` ≠ наш сгенерированный → C `FilterNotSelected{game, selected}`;
  - `item_filter_loaded_successfully=<имя>` ≠ `item_filter` → C `FilterLoadFailed`;
  - `item_filter_sound_volume2=0` → Warning `FilterVolumeZero` (**[проверить]**, открывает ли игра файл при громкости 0);
  - `mute_in_background=true` → Info (может влиять на звук в фоне, **[проверить]**).

  Проверено на машине владельца: PoE1 пишет `item_filter=` и `item_filter_loaded_successfully=`. Для PoE2 ключ появится, когда фильтр выбран **[проверить]**.
- **Свежесть.** Игра запущена, текущая зона — карта, прошло больше `noEventsWarnMin` (по умолчанию 15) минут без событий фильтра → Warning `NoFilterEvents`. Эвристику можно выключить.

---

## 4. Состояние, контекст и MVC

### 4.1. Модель (AppState, владеет core loop)

```
AppState
├─ config: Arc<CompiledConfig> (revision, commitId)
├─ problems: ProblemRegistry
├─ health: Map<ComponentId, Health>
├─ games: Map<GameId, GameState { session: Option<Session{id, pid, startTime, exe}>, zone, areaKind, lastDeathAt,
│                                   filter: FilterState{selected, loadedOk, volume}, lastFilterEventAt }>
├─ sources: Map<SourceKey, SourceState{mode, status}>
├─ targets: Map<TargetId, TargetRuntime{generation, arbiter, health}>
├─ stages: Map<(PipelineId, StageId), StageState>   // окна склейки, троттлинг
├─ runs: Ring<RunRecord, 1000>, counters
└─ flags: { paused, logOnly, foreground: Option<GameId>, network, powerState }
```

### 4.2. Контекст одного прогона (RunCtx)

```
RunCtx {
  event: { id, seq, receivedAt, observedAt, game, type, name, count, origin{source, pid, exe, sessionId, confidence} },
  game:  { sessionId, zone, areaKind: town|hideout|map|other|unknown, inMap, lastDeathAt, filterSelected },
  app:   { paused, logOnly, test: bool, soundMode },
  vars:  Map,          // стадии могут класть значения для шаблонов действий
  trace: Vec<Step>     // ≤ 32 записи
}
```

Шаблоны параметров действий (тело вебхука, payload MQTT, data для HA) видят `event.*`, `game.*`, `vars.*`, например: `{"text": "Упал {{event.name}} в {{game.zone}}"}`.

### 4.3. Вид (View model) и контроллер

- **Модель:** `AppState` в ядре.
- **Вид:** ядро само вычисляет **StatusView** — то, что нужно UI и трею. Сырое состояние наружу не отдаётся:

  ```
  StatusView { overall: ok|warning|error|fatal, tray: {level, tooltipKey, params},
               problems[], games[{id, running, zone, filter:{selected, ok}}],
               sources[], targets[{id, name, health, lastResult}],
               pipelines[{id, name, effectiveHealth, lastRun}], recentRuns[≤50] }
  ```

  Отдача: `status.snapshot` + поток `status.delta {version, patches}` (по версии, чтобы UI мог перезапросить снимок после пропуска).
- **Контроллер:** команды JSON-RPC меняют модель только через core loop:
  - `config.patch`;
  - `problems.ack`;
  - `targets.probe`;
  - `pipeline.dryRun`;
  - `app.pause` / `app.resume`;
  - `app.setLogOnly`;
  - `sounds.import`;
  - `diagnostics.report`.

  Трей хоста — это тоже вид: подписан на тот же `StatusView.tray`.

---

## 5. Настройки (что конфигурируется в v1)

### 5.1. Список параметров

| Группа | Параметр | По умолчанию | Проверка |
|---|---|---|---|
| app | `language` | системный (ru/en) | из списка |
| app | `paused` | false | — |
| app | `logOnly` (действия не выполняются, только трасса) | false | — |
| app | `uiPort` | 55505 | 1024–65535 |
| app | `startWithOs`, `minimizeToTray` | true, true | — |
| notifications | `toasts` | true | — |
| notifications | `minLevel` | warning | info/warning/error |
| notifications | `quietWhileGaming` | true | — |
| notifications | `maxPer10Min` | 3 | 1–20 |
| sound | `mode`: `normal` / `lightOnly` (тихий режим: игра «играет» почти беззвучный файл, свет работает) | normal | — |
| sound | на событие: `source`: `filter` (звук из исходного фильтра) / `default` («свист») / `custom` (путь или загруженный файл) | filter → default | **custom:** `.wav`/`.mp3`, ≤ 2 МБ, ≤ 5 с, читается декодером. Чем длиннее звук, тем дольше файл открыт (для oplock это «слепое окно») |
| filter | `source` (исходный фильтр), `generatedName`, `autoRegenerate` | —, `<имя>-FilterLight`, false | файл существует, парсится |
| sources | `filterSound.mode` | auto | auto/cloudfiles/oplock/off |
| sources | `clientLog.enabled` | true | — |
| pipeline | `acceptMaxAgeMs` | 1500 | 100–10000 |
| pipeline | `coalesce.windowMs` (на пайплайн) | 500 | 0–5000 |
| targets | `timeoutMs` | 3000 | 100–30000 |
| targets | `arbiter.{onConflict, maxQueue, startDeadlineMs, restoreAfter, resourceKey}` | priority, 4, 3000, true, — | — |
| targets | `health.{mode, intervalS, failThreshold}` | auto, 120, 3 | — |
| health | `noEventsWarnMin` | 15 | 0 = выкл. |
| debug | `logLevel`, `traceAllRuns` | info, false | — |

### 5.2. Загрузка конфига: все исходы

| Ситуация | Что делает ядро | Проблема |
|---|---|---|
| Файла нет | Конфиг по умолчанию, `firstRun` | — |
| Битый JSON | Файл → `config.bad-<время>.json`, загрузить `config.last-good.json` | C `ConfigCorruptRecovered` |
| Битый и `last-good` тоже | По умолчанию в памяти. **Не перезаписывать** битые файлы | C Error `ConfigLost` + модалка один раз |
| `schemaVersion` новее нашего (откатили версию программы) | Только чтение: работаем, но запись запрещена | C `ConfigFromNewerVersion` |
| Миграция упала | Как «битый», исходник сохраняется рядом | C |
| Неизвестные поля | Сохраняются как есть (не теряем настройки будущих версий) | — |
| Пайплайн невалиден (с диска) | Только он `disabled` | C `PipelineInvalid{id, errors}` |
| `secret://` не найден в хранилище | Цель `disabled` | C `SecretMissing{target}` |
| `storage.write` не удался (диск полон, нет прав) | Новый снимок **не** применяется, UI получает ошибку | B `ConfigWriteFailed` |
| Результат записи неизвестен (таймаут) | Следующая запись — только после перечитывания файла | B |

---

## 6. Обработчики: единый контракт

Каждый обработчик — стадия, плагин или разборщик строки лога — возвращает не исключение, а результат:

```rust
enum Outcome<T> { Ok(T), Skip(Reason) /* класс A */, Fail(PluginError | StageError) }
```

- Стадии чистые: `Fail` у стадии возможен только как класс E (баг).
- Плагины: каждый вызов `execute`/`health` обёрнут ядром:
  - таймаут;
  - `catch_unwind` → `Bug`;
  - пассивная статистика здоровья;
  - перевод в Problem по таблице §1.3.

  Плагин не может уронить ни core loop, ни соседей.
- Разбор `Client.txt`:
  - невалидный UTF-8 → декодирование с заменой символов + счётчик;
  - строка > 64 КБ → отбросить + счётчик;
  - неизвестный формат строки → игнор (не ошибка).

---

## 7. Каталог тестов

**Обозначения:**
- **U** — юнит-тест чистой функции;
- **P** — property-тест;
- **S** — сценарий на детерминированном core loop с виртуальным временем: на вход список `(t, сообщение)`, на выходе проверяем намерения, проблемы и StatusView;
- **F** — fault injection: фейки плагинов и хоста с заданными сбоями;
- **I** — интеграция на Windows;
- **M** — ручная проверка в игре.

### 7.1. Бизнес-логика

| ID | Дано / когда / тогда |
|---|---|
| S-PIPE-01 | Пайплайн divine→lamp1; drop/divine от живой сессии → 1 намерение lamp1, прогон `ok` |
| S-PIPE-02 | Два пайплайна на одно событие → оба выдали намерения, порядок `(priority, id, actionIndex)` |
| S-PIPE-03 | Условие `not inTown`, зона = город → Skip(condition), без намерений, причина в трассе |
| S-PIPE-04 | Условие на зону, зона `unknown` → поведение по правилу unknown (по умолчанию ложь), это видно в трассе |
| S-PIPE-05 | `logOnly=true` → намерения записаны, `execute` не вызывался |
| S-PIPE-06 | `pipeline.dryRun` с `test=true` → проходит все стадии, плагин получает `test=true` |
| S-PIPE-07 | `paused=true` → события принимаются, прогонов нет, StatusView «пауза» |
| S-COAL-01..05 | Окно 0 / 300 / 1000; пачка из 10 за 400 мс → 1 + `batch_end{count:10}`; разные имена не склеиваются; разные игры не склеиваются; окно фиксировано от первого события |
| P-COAL-01 | Любой поток событий → не больше 1 выпуска на ключ за окно |
| S-VER-01 | pid сессии совпал → принято |
| S-VER-02 | pid чужой, exe explorer → Skip(foreign_process) |
| S-VER-03 | pid неизвестен, `process.info` ответил PathOfExile → сессия создана, принято |
| S-VER-04 | `process.info` не ответил за 200 мс → Skip(unverified) |
| S-VER-05 | oplock без pid, игр нет → Skip(game_not_running) |
| S-VER-06 | oplock: все звуки фильтра за 50 мс → Skip(filter_probe) + `filter_reloaded` |
| S-VER-07 | Повторно использованный pid (другой startTime) → не принята старая сессия |
| S-AGE-01 | Событие старше `acceptMaxAgeMs` → Skip(too_old) |
| S-ARB-01 | Дроп (80), через 20 мс смерть (90), `priority` → I1 Preempted, I2 Done |
| S-ARB-02 | Смерть (90), потом дроп (80) → дроп в очереди, выполнен после, если возраст < `startDeadline` |
| S-ARB-03 | То же, но смерть 4000 мс → дроп Expired |
| S-ARB-04 | `queue`: строгий FIFO независимо от приоритета |
| S-ARB-05 | Переполнение очереди `priority` → выброшено худшее ожидающее |
| S-ARB-06 | Запоздалый `Done` старого `executionId` после вытеснения → игнор, состояние цели не меняется |
| S-ARB-07 | Две цели с одним `resourceKey` → один арбитр |
| P-ARB-01 | Любая последовательность → у каждого намерения ровно одно терминальное состояние, очередь ≤ `maxQueue` |
| S-SESS-01 | `game.exited` во время эффекта → эффект доигрывает, очередь игры Cancelled, окна удалены |
| S-SESS-02 | `game.exited` пришёл после нового `game.started` с тем же pid → новая сессия не закрыта |
| S-CFG-01 | Горячая смена: событие до swap идёт по rev 17, после — по rev 18 |
| S-CFG-02 | Изменился `windowMs` стадии → её состояние сброшено, таймеры отменены |
| S-CFG-03 | Цель изменена во время выполнения → старое поколение доигрывает, новые задачи в новом, `teardown` старого |
| S-CTX-01..04 | Строки лога: смена зоны, хайдаут/город/карта, смерть, подделка через чат не меняет зону |
| S-FLT-01..04 | Разбор ini: наш фильтр выбран / не наш / не загрузился / громкость 0 → соответствующие проблемы и `Resolved` при исправлении |
| S-PROB-01 | Проблема дедуплицируется: 100 ошибок → 1 запись, `count=100` |
| S-PROB-02 | Условие ушло → `Resolved`, трей вернулся в зелёный |
| S-PROB-03 | `ack` → нет повторного toast, пока не изменятся `params` |
| S-NOTIF-01 | Игра на переднем плане → toast копятся, после `foreground=null` — выданы, не больше `maxPer10Min` |
| S-IMPACT-01 | Цель down → пайплайны с ней `effectiveHealth = degraded/down`, трей по худшему |

### 7.2. Технические сбои (fault injection)

| ID | Дано / когда / тогда |
|---|---|
| F-CFG-01 | Конфига нет → по умолчанию, `firstRun` |
| F-CFG-02 | Битый JSON → `last-good`, проблема `ConfigCorruptRecovered`, битый переименован |
| F-CFG-03 | Битые оба → по умолчанию в памяти, ничего не перезаписано, `ConfigLost` |
| F-CFG-04 | `schemaVersion` из будущего → только чтение, запись отклоняется |
| F-CFG-05 | `storage.write` = ошибка «диск полон» → снимок не применён, `ConfigWriteFailed` |
| F-CFG-06 | `storage.write` завис → таймаут, перечитывание перед следующей записью, актор не заблокирован |
| F-CFG-07 | Два `patch` с одной ревизией → второй `conflict` |
| F-CFG-08 | Нет секрета → цель `disabled`, `SecretMissing` |
| F-HA-01..05 | 200 → ok; 401 → `TargetAuthFailed` (C) без повторов; 502 ×3 → Down + проба с увеличивающейся паузой; таймаут → Down; DNS не резолвится → Down `Unreachable` |
| F-WH-01..04 | 2xx ok; 4xx `Rejected`; 5xx `Unavailable`; ответ после таймаута → не повторяется без `retryOnTimeout` |
| F-MQ-01..03 | Брокер недоступен на старте → переподключение, публикации Expired; брокер вернулся → Ok; `retain=false` в каждом сообщении |
| F-TY-01..05 | Устройство «занято» → `TargetBusyByOtherClient`; IP сменился → найдено UDP-поиском; ключ сменился → `TargetAuthFailed`; протокол не тот → C с текущей версией; вспышка прервана → состояние восстановлено один раз на цепочку |
| F-PLG-01 | Плагин паникует → `Bug`, проблема E, соседние цели работают |
| F-PLG-02 | Плагин висит дольше таймаута → `Timeout`, слот освобождён, core loop не задет |
| F-NET-01 | `network offline` → одна проблема `NetworkOffline`, пробы молчат; `online` → внеочередные пробы |
| F-PWR-01 | Сон 2 часа → `power.resumed` → окна и дедлайны по монотонному времени не «сработали задним числом», пробы целей |
| F-HOST-01 | Колбэк хоста (`notify`) висит → Q4 копит до лимита и схлопывает, core loop не задет |
| F-HOST-02 | Хост шлёт битый JSON 20 раз → ошибки вызывающему, проблема `HostProtocolErrors` |
| F-Q-01 | Поток 10 000 событий/с → `Q1-data` теряет старые, `Q1-ctl` ничего не теряет, метрики потерь растут |
| F-LOG-01..05 | `Client.txt` нет → `SourceDown(clientLog)`, ждём файл; обрезан → читаем с начала; невалидный UTF-8 → замена символов; половина строки → дочитывается; строка 1 МБ → отброшена |
| F-SRC-01 | Хост: `source.status down (sync root removed)` → проблема, пайплайны этой игры `down`, предложено `RunProbe` |
| F-SND-01 | Звуковой файл удалён/заблокирован антивирусом → хост восстанавливает; если не смог → `SoundFileBroken{event}` |
| F-CORE-01 | Паника в core loop → `faulted`, FFI возвращает ошибку, хост показывает D |
| F-FFI-01 | Строки не UTF-8, нулевая длина, огромный буфер → ошибки без паники |
| F-SHUT-01 | Выключение при активном эффекте и висящем плагине → завершено за ≤ `timeoutMs`, `teardown` вызван |

### 7.3. Windows-хост и ручные проверки

| ID | Что |
|---|---|
| I-CF-01..04 | Cloud Files: открытие из подпроцесса → событие с pid/exe; своё открытие → нет события; sync root удалён снаружи → `source down`; CldFlt остановлен → режим oplock |
| I-OP-01..03 | oplock: событие на открытие; закрытие хоста при ожидающем I/O → нет порчи памяти (баг прототипа, ревью #4); зависание обработчика → watchdog |
| I-PROC-01..02 | Опрос процессов: запуск/выход игры → `game.started/exited` с `startTime`; два клиента PoE1 |
| I-INI-01 | Смена фильтра в игре → ini изменился → `FilterNotSelected` / `Resolved` |
| I-UI-01..03 | Порт занят → следующий; Host/Origin чужие → 403; без кода → 401 |
| M-01..08 | В игре: дроп каждого тира → свет; смена фильтра; громкость фильтра 0 **[проверить]**; игра в фоне; PoE2; пачка с босса; FilterLight закрыт → звук в игре есть (P4); выключить лампу из розетки посреди игры → toast после выхода из полноэкрана |

---

## 8. Что меняется в core.md

- `PluginError` расширяется: `Auth`, `Bug` (§1.3).
- Добавляются сообщения хоста `network`, `power`, `foreground`, `session.locked/unlocked`, `gameConfig.ini {game, text}`.
- `StatusView` и `ProblemRegistry` — новые части модели (§4).
- `app.paused`, `app.logOnly`, `sound.mode` — новые поля конфига.

## 9. Расхождения Claude и Астры — на решение

_(заполняется после сравнения черновиков)_
