# FilterLight

Подсветка комнаты (и любые действия умного дома) на дроп в Path of Exile 1 / 2.

Игра проигрывает звуковой файл фильтра предметов на каждый дроп. FilterLight средствами ОС видит открытие этого файла и передаёт событие плагинам действий. В MVP входят Webhook, MQTT и Home Assistant. Устройствами Tuya можно управлять через Home Assistant. Прямое управление Tuya по LAN и его проверка на реальном устройстве запланированы после MVP.

- [Настройка светодиодной ленты MiBoxer](docs/testing/miboxer.md) через сцену Smart Life, вспышку Home Assistant или Zigbee2MQTT
- Спецификация: [docs/spec/SPEC.md](docs/spec/SPEC.md)
- Архитектура ядра: [core.md](docs/architecture/core.md), [reliability.md](docs/architecture/reliability.md), [discovery.md](docs/architecture/discovery.md)
- Правила разработки для людей и агентов: [AGENTS.md](AGENTS.md) (Claude Code подключает его через [CLAUDE.md](CLAUDE.md))
- План MVP и отложенные задачи — [docs/plan/mvp-roadmap.md](docs/plan/mvp-roadmap.md)
- Локальная сборка и проверки через Makefile — [docs/development.md](docs/development.md)
- Исследование: [docs/research/research.md](docs/research/research.md)
- Прототип-стенд (C#, Windows, рабочее имя LedDrop) убран из дерева на этапе спецификации. Сейчас идёт реализация MVP. Код остался в истории git, коммит `93b4646`.

Принципы: не читаем память игры, не трогаем её файлы, работаем только с фильтром пользователя и своими звуковыми файлами.
