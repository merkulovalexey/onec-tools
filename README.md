# v8tool

Читает, сравнивает и пересобирает `.cf` и `.cfe` 1С:Предприятия 8.3 без платформы.

> Файлы, созданные `patch` и `pack`, проверены загрузкой через `ibcmd` 8.3.27. Установка через Конфигуратор пока не проверялась, поэтому не ставьте их на рабочие базы.

```sh
cargo build --release      # target/release/v8tool

v8tool info X.cfe
v8tool diff old.cfe new.cfe --text
v8tool modules X.cf out/
v8tool patch X.cfe --from src/cfe/X --out Y.cfe
v8tool unpack X.cfe dir/ && v8tool pack dir/ Y.cfe
v8tool verify Y.cfe
```

`patch` заменяет только код существующих модулей. Если менялись метаданные, формы или макеты, собирайте файл платформой: `onec-dev cf build`.

- [TZ.md](TZ.md) — техническое задание, результаты проверки, ограничения и план
- [docs/FORMAT.md](docs/FORMAT.md) — описание формата
