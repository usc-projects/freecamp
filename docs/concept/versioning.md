# Версионирование Freecamp

Канонический стандарт версионирования (схема `MAJOR.MINOR.REVISION.BUILD`,
правила инкремента с переносами, синхронизация артефактов и правила
CHANGELOG) унифицирован для любого приложения и перенесён в базу знаний
пользователя: `~/knowledge-base/20-knowledge/development/tools/application-versioning.md`
(DECISION от 2026-12-14; история внедрения во Freecamp —
`freecamp-versioning.md` там же).

## Инстанциация во Freecamp

- Файл `VERSION` в корне хранит полную версию `MAJOR.MINOR.REVISION.BUILD`;
  он правится вручную при изменении кода приложения.
- Cargo принимает только трёхкомпонентный semver, поэтому в `Cargo.toml`
  указана `MAJOR.MINOR.REVISION`, а `BUILD` подмешивается build-скриптом
  (`crates/core/build.rs`) через переменную `FREECAMP_FULL_VERSION`.
  Build-скрипт только читает `VERSION` и никогда его не меняет.
- Логика переноса — в `crates/core/src/version.rs` (чистые функции с тестами):

  - `bump_code_change()` — обычная правка кода: `REVISION`++, `BUILD`++.
  - `bump_minor_feature()` — новая функция: `MINOR`++, `REVISION` = 0, `BUILD`++.

- Бейдж версии в `README.md` содержит полную версию и синхронизируется
  при каждой смене версии.
