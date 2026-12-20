# FilterLight

Подсветка комнаты (и любые действия умного дома) на дроп в Path of Exile 1 / 2.

Игра проигрывает звуковой файл фильтра предметов на каждый дроп. FilterLight средствами ОС видит открытие этого файла и передаёт событие плагинам действий: Webhook, MQTT, Home Assistant, Tuya.

- Спецификация: [docs/spec/SPEC.md](docs/spec/SPEC.md)
- Исследование: [docs/research/research.md](docs/research/research.md)
- Прототип-стенд (C#, Windows, рабочее имя LedDrop): [prototype/LedDrop](prototype/LedDrop)

Принципы: не читаем память игры, не трогаем её файлы, работаем только с фильтром пользователя и своими звуковыми файлами.