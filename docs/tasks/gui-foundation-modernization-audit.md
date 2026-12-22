# GUI foundation modernization — аудит зависимостей

> **Дата проверки:** 2026-12-21.
>
> **Задание:** [gui-foundation-modernization.md](gui-foundation-modernization.md), §2 и этап 1 порядка реализации.
>
> **Метод:** манифесты workspace (все секции, включая target/dev/build),
> `Cargo.lock` (543 пакета) и crates.io API (`max_stable_version`,
> `rust_version` и лицензия выбранной версии). Advisories проверялись
> OSV API (`querybatch`, ecosystem `crates.io`) по всем пакетам lockfile;
> `cargo audit`/`cargo deny` в окружении не установлены. После upgrade
> OSV-запрос повторяется (§2, политика п.10).
>
> **Toolchain:** локальный baseline — Rust 1.100.0; Rust 1.100.1
> (latest stable на дату аудита) успешно установлен через rustup для пиннинга
> в `rust-toolchain.toml` на этапе 2.

## Ключевые выводы

- Потолок MSRV среди latest stable прямых зависимостей — **1.95**
  (`egui`/`eframe` 0.38, `parking_lot` 0.13, `sysinfo` 0.40). Workspace
  `rust-version = "1.82"` поднимается минимум до 1.95 на этапе 2.
- Крупные отставания (нужна API-миграция, не только lock):
  `egui`/`eframe` 0.29→0.38, `reqwest` 0.12→0.13, `lofty` 0.18→0.26,
  `rusqlite` 0.32→0.44, `zip` 2→9, `sysinfo` 0.33→0.40, `toml` 0.8→1.2,
  `thiserror` 1→2, `rand` 0.8→0.10, `aes-gcm` 0.10→0.11, `sha2` 0.10→0.11.
- Дубли версий в lock из-за отстающих прямых constraints (схлопнутся после
  upgrade прямых зависимостей): `base64` 0.22+0.23, `rand` 0.8/0.9/0.10,
  `thiserror` 1+2, `toml` 0.8+1.2.
- OSV по текущему lock (2026-12-21): `zip` 2.6.1 — 9 advisories
  (в т.ч. RUSTSEC-2026-0367/0368/0369, GHSA-8hxf-qr8p-62x4);
  `serde_json` 1.0.154 — RUSTSEC-2026-0649/0650/0659;
  `libsqlite3-sys` 0.30.1 — RUSTSEC-2026-0459 (CVE в bundled SQLite);
  unmaintained-нотификации: `paste`, `ttf-parser`, `zbus_names`, `zvariant*`.
  Все закрывается upgrade (zip 9, serde_json patch, rusqlite 0.44) и
  перепроверяется после миграции.
- Лицензии latest-версий — MIT/Apache-2.0/ISC, совместимы с GPL-3.0-or-later;
  `ring` остаётся на стабильной ветке 0.17 (новее stable нет).
- Временных исключений на дату аудита не предлагается: несовместимости,
  найденные при миграции, оформляются отдельными записями здесь же
  (причина, advisory/changelog, тест, версия повторной оценки).

## Прямые зависимости

| Crate | Current | Lock | Latest stable | MSRV (latest) | License | Decision |
|---|---|---|---|---|---|---|
| `aes-gcm` | 0.10 (workspace) | 0.10.3 | 0.11.1 | 1.85 | Apache-2.0 OR MIT | Upgrade (crypto) |
| `arboard` | 3 (workspace) | 3.7.0 | 3.7.0 | 1.71.0 | MIT OR Apache-2.0 | Already latest |
| `async-trait` | 0.1 (workspace) | 0.1.92 | 0.1.92 | 1.71 | MIT OR Apache-2.0 | Already latest |
| `base64` | 0.22 (workspace) | 0.22.1, 0.23.1 | 0.23.1 | 1.71.0 | MIT OR Apache-2.0 | Upgrade (utility) |
| `clap` | 4 (workspace) | 4.6.10 | 4.6.10 | 1.85 | MIT OR Apache-2.0 | Already latest (lock refresh) |
| `directories` | 5 (workspace) | 5.0.1 | 6.0.0 | — | MIT OR Apache-2.0 | Upgrade (utility) |
| `eframe` | 0.29 (workspace) | 0.29.1 | 0.38.1 | 1.95 | MIT OR Apache-2.0 | Upgrade (GUI family) |
| `egui` | 0.29 (workspace) | 0.29.1 | 0.38.1 | 1.95 | MIT OR Apache-2.0 | Upgrade (GUI family) |
| `fs2` | 0.4 (workspace) | 0.4.3 | 0.4.3 | — | MIT/Apache-2.0 | Already latest |
| `futures` | 0.3 (workspace) | 0.3.34 | 0.3.34 | 1.71 | MIT OR Apache-2.0 | Already latest (0.3 line) |
| `html-escape` | 0.2 (workspace) | 0.2.15 | 0.3.1 | 1.58 | MIT | Upgrade (parsing) |
| `ico` | 0.6 (workspace) | 0.6.0 | 0.6.0 | — | MIT | Already latest |
| `image` | 0.25 (workspace) | 0.25.10 | 0.25.10 | 1.88.0 | MIT OR Apache-2.0 | Already latest |
| `lofty` | 0.18 (workspace) | 0.18.2 | 0.26.0 | 1.89 | MIT OR Apache-2.0 | Upgrade (media) |
| `lucide-static-svg` | 1.86 (workspace) | 1.86.0 | 1.94.0 | — | MIT AND ISC | Minor update within constraint |
| `mlua` | 0.12 (workspace) | 0.12.3 | 0.12.3 | 1.88 | MIT | Already latest |
| `parking_lot` | 0.12 (workspace) | 0.12.5 | 0.13.0 | 1.95 | MIT OR Apache-2.0 | Upgrade (utility) |
| `rand` | 0.8 (workspace) | 0.10.4, 0.8.8, 0.9.5 | 0.10.5 | 1.85 | MIT OR Apache-2.0 | Upgrade (utility) |
| `rcgen` | 0.13 (workspace) | 0.13.2 | 0.14.12 | 1.88 | MIT OR Apache-2.0 | Upgrade (crypto/TLS) |
| `reqwest` | 0.12 (workspace) | 0.12.28 | 0.13.5 | 1.85.0 | MIT OR Apache-2.0 | Upgrade (network) |
| `resvg` | 0.50 (workspace) | 0.50.0 | 0.51.0 | 1.89.0 | Apache-2.0 OR MIT | Upgrade (media) |
| `rfd` | 0.15 (workspace) | 0.15.4 | 0.18.0 | 1.92 | MIT | Upgrade (GUI) |
| `ring` | 0.17 (workspace) | 0.17.14 | 0.17.14 | 1.66.0 | Apache-2.0 AND ISC | Already latest stable (0.17 line) |
| `rusqlite` | 0.32 (workspace) | 0.32.1 | 0.44.0 | 1.89.0 | MIT | Upgrade (storage) |
| `rustls` | 0.23 (workspace) | 0.23.46 | 0.23.49 | 1.71 | Apache-2.0 OR ISC OR MIT | Patch update |
| `serde` | 1 (workspace) | 1.0.229 | 1.0.230 | 1.71 | MIT OR Apache-2.0 | Patch update |
| `serde_json` | 1 (workspace) | 1.0.154 | 1.0.157 | 1.71 | MIT OR Apache-2.0 | Patch update — OSV advisories |
| `sha2` | 0.10 (workspace) | 0.10.9 | 0.11.3 | 1.88 | MIT OR Apache-2.0 | Upgrade (crypto) |
| `sysinfo` | 0.33 (workspace) | 0.33.1 | 0.40.5 | 1.95 | MIT | Upgrade (utility) |
| `tempfile` | 3 | 3.27.0 | 3.27.0 | 1.63 | MIT OR Apache-2.0 | Already latest |
| `thiserror` | 1 (workspace) | 1.0.69, 2.0.21 | 2.0.21 | 1.77 | MIT OR Apache-2.0 | Upgrade (serialization/util) |
| `time` | 0.3 (workspace) | 0.3.55 | 0.3.55 | 1.88.0 | MIT OR Apache-2.0 | Already latest |
| `tokio` | 1 (workspace) | 1.54.1 | 1.55.0 | 1.85 | MIT | Patch update |
| `toml` | 0.8 (workspace) | 0.8.23, 1.2.3+spec-1.1.0 | 1.2.3+spec-1.1.0 | 1.85 | MIT OR Apache-2.0 | Upgrade (serialization) |
| `tracing` | 0.1 (workspace) | 0.1.44 | 0.1.45 | 1.71.0 | MIT | Patch update |
| `tracing-subscriber` | 0.3 (workspace) | 0.3.23 | 0.3.24 | 1.71.0 | MIT | Patch update |
| `url` | 2 (workspace) | 2.5.9 | 2.5.9 | 1.63 | MIT OR Apache-2.0 | Already latest |
| `usvg` | 0.50 (workspace) | 0.50.0 | 0.51.0 | 1.89.0 | Apache-2.0 OR MIT | Upgrade (media) |
| `winreg` | 0.52 | 0.52.0 | 0.56.0 | 1.60 | MIT | Upgrade (Windows target) |
| `winresource` | 0.1 | 0.1.34 | 0.1.34 | — | MIT | Already latest |
| `zip` | 2 (workspace) | 2.6.1 | 9.10.0 | 1.89 | MIT | Upgrade (storage) — OSV advisories |

Evidence по каждой строке: страница крейта на crates.io
(`https://crates.io/crates/<name>`) и changelog репозитория из поля
`repository` ответа API; для major-линеек (egui/eframe/egui_extras) —
официальные CHANGELOG из задания §2.

## Планируемые добавления (не являются текущими зависимостями)

Проверены по crates.io API на ту же дату; включаются на этапах интеграции:

| Crate | Latest stable | Назначение |
|---|---|---|
| `egui_extras` | 0.38.1 | `TableBuilder` (прототип §4) |
| `egui_kittest` | 0.38.1 | UI-тесты (§6) |
| `egui_dock` | 0.23.0 | Кандидат в docking: прототип §3 |
| `egui_dockspace` | 0.9.0 | Альтернативный кандидат: оценка §3 |

## Feature/target-заметки для миграции

- `reqwest` (workspace): `default-features=false` + `rustls-tls, stream, gzip,
  brotli, cookies, json, socks` — имена features перепроверить в 0.13.
- `eframe`: `default-features=false` + `default_fonts, glow` — renderer features
  актуальной линейки перепроверить, второй renderer не включать.
- `rusqlite`: features `bundled, backup` — bundled SQLite обновляется вместе
  с крейтом (закрывает RUSTSEC-2026-0459).
- `image`: `default-features=false` + `jpeg, png, webp, gif`.
- `mlua`: `lua54, vendored`. `zip`: только `deflate`. `rustls`: `ring, std, tls12`.
- `winreg` и `winresource` — Windows-target/build; проверять в Windows jobs CI.
- Linux glibc 2.35 baseline: проверить сборку на Ubuntu 22.04 с Rust 1.100.1
  до фиксации toolchain; при несовместимости — документированное исключение.

## Следующий шаг

Этап 2 задания: `rust-toolchain.toml` (1.100.1), подъём workspace MSRV,
manifests и пересоздание `Cargo.lock` средствами Cargo, затем API-миграция
группами (GUI family → network → serialization/media/crypto/storage →
remaining) с fmt/clippy/test после каждой группы.

## Перепроверка после миграции (2026-12-22)

Миграция выполнена (toolchain 1.100.1 запиннен, MSRV 1.95, все прямые
зависимости обновлены до latest stable из таблицы выше, lock пересоздан).
Повторный OSV `querybatch` по новому lockfile (549 пакетов):

- `zip`, `libsqlite3-sys`, `ttf-parser`, `zbus*` advisories ушли вместе
  с upgrade (zip 9.10, rusqlite 0.44, egui 0.38-стек).
- `serde_json` обновлён патчем 1.0.154 → 1.0.157, три advisory закрыты.
- Остался только RUSTSEC-2024-0436 (`paste` 1.0.15, unmaintained-нотификация,
  не уязвимость): транзитивная proc-macro зависимость lofty 0.26.
  Прямого контроля нет; переоценка — при следующем обновлении lofty.

## Прототипы: docking и TableBuilder (2026-12-22)

Прототипы реализованы как примеры (`cargo run --example dock_prototype` /
`--example table_prototype`, в release-пакеты не попадают) на тех же
view-моделях; production-рендереры не тронуты.

### Docking (`egui_dock` 0.23) — не внедряем

Дерево из трёх областей воспроизводится (левая колонка 25% с вложенным
делением Links/Log, центр, метаданные справа), сплиттеры перетаскиваются.
Отклонено как production-система: модель egui_dock — вкладки, а панели
Freecamp не вкладки (Links и Log видны одновременно, Queue/Collection —
переключатель внутри одной области); для фиксированной предсказуемой
раскладки приходится отключать close/drag/float/add, т.е. использовать
меньшую часть фреймворка при том, что текущие сплиттеры уже дают
drag/двойной клик/сохранение пропорций/минимальные ширины и покрыты
тестами. Нижняя панель в любом случае оставалась бы вне dock-области.

### TableBuilder (`egui_extras` 0.38) — не заменяем production-таблицу

Замер (headless-тест `tablebuilder_prototype_measures_large_list`):
5500 синтетических строк → отрисовано 23 замыкания строк (виртуализация
работает), первый проход 33 мс — производительность сопоставима с текущим
кастомным рендерером. Отклонено как замена по функциональным пробелам,
проверенным по API и в прототипе:

- нет colspan: заголовок группы домена помещается только в первую ячейку,
  визуальная иерархия групп теряется;
- `rows()` предполагает единую высоту строки; иерархия групп/альбомов/
  треков разной высоты (25/28/24) требует ручных оффсетов в ущерб
  встроенной виртуализации;
- автосайз по двойному клику (`auto_size_this_frame`) меряет только
  отрисованное содержимое, а требование — по всей модели данных
  (фаза два §2.3); наш текущий autosize это выполняет.

Текущий специализированный рендерер сохраняется; дальнейшая работа
(§8 этапы 8–10) — выделение из него общих компонентов и токенов, а не
замена движка. Зависимости `egui_dock`/`egui_extras` оставлены ради
примеров и headless-тестов прототипов.

Linux CI дополнительно устанавливает `libwayland-dev`/`libxkbcommon-dev`
(требования сборки winit 0.38); glibc 2.35 baseline проверяется
Linux-job CI для коммита миграции.

## UI-тесты (egui_kittest, 2026-12-22)

Добавлены headless UI-тесты на `egui_kittest` 0.38 (harness на настоящем
`FreecampApp`): открытие Settings кликом с блокировкой фона модалкой и
закрытием по Escape, поиск настроек с переходом к полю (tab+scroll-to),
сортировка кликом по заголовку таблицы. Для доступности и тестируемости
текстовым полям в панелях и Settings добавлен явный `labelled_by`
(accesskit-имя от соседней подписи), заголовок сортировки таблицы теперь
настоящий `Label`-виджет вместо painter-текста. Визуальная приёмка на
Windows остаётся невыполненной в этом окружении (headless Linux).
