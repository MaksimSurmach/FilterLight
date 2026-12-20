# FilterLight

Подсветка комнаты (и любые действия умного дома) на дроп в Path of Exile 1 / 2.

Игра проигрывает звуковой файл фильтра предметов на каждый дроп. FilterLight средствами ОС видит открытие этого файла и передаёт событие плагинам действий: Webhook, MQTT, Home Assistant, Tuya.

- Спецификация: [docs/spec/SPEC.md](docs/spec/SPEC.md)
- Архитектура ядра: [core.md](docs/architecture/core.md), [reliability.md](docs/architecture/reliability.md), [discovery.md](docs/architecture/discovery.md)
- Правила разработки для людей и агентов: [AGENTS.md](AGENTS.md) (Claude Code подключает его через [CLAUDE.md](CLAUDE.md))
- Исследование: [docs/research/research.md](docs/research/research.md)
- Прототип-стенд (C#, Windows, рабочее имя LedDrop) убран из дерева: сейчас идёт только спецификация. Код остался в истории git, коммит `93b4646`.

Принципы: не читаем память игры, не трогаем её файлы, работаем только с фильтром пользователя и своими звуковыми файлами.