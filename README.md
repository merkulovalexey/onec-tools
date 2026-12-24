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

## Linux

Статические бинарники для x86_64 и aarch64 собираются в Docker и работают в любом дистрибутиве. Архивы появятся в `dist/`:

```sh
docker buildx build --platform linux/amd64 -o dist .
docker buildx build --platform linux/arm64 -o dist .
```

## Ограничения

`patch` заменяет только код существующих модулей. Если менялись метаданные, формы или макеты, собирайте файл платформой: Конфигуратором или `ibcmd`.

## Документация

- [TZ.md](TZ.md) — техническое задание, результаты проверки, ограничения и план
- [docs/FORMAT.md](docs/FORMAT.md) — описание формата

## Лицензия

[MIT](LICENSE-MIT) или [Apache 2.0](LICENSE-APACHE) — на ваш выбор.

Если вы явно не указали иное, любой ваш вклад в проект, как он определён в лицензии Apache 2.0, распространяется на условиях обеих лицензий без дополнительных требований.
