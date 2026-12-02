# Протокол Bandcamp (неофициальный)

> Документ описывает, как Freecamp взаимодействует с Bandcamp. Bandcamp **не
> предоставляет публичного API**; всё, что здесь описано, получено анализом
> HTML-страниц и их встроенных JSON-блобов. Документ предназначен для
> разработчиков и агентов, которые поддерживают сетевой слой Freecamp, и должен
> всегда соответствовать текущей реализации в `crates/core/src/bandcamp`.

## Содержание

1. [Общая картина](#1-общая-картина)
2. [Определение типа страницы](#2-определение-типа-страницы)
3. [Страница альбома/трека (`data-tralbum`)](#3-страница-альбома-трека-data-tralbum)
4. [Блок `ld+json` (schema.org)](#4-блок-ldjson-schemaorg)
5. [Поток 128 kbps (`mp3-128`)](#5-поток-128-kbps-mp3-128)
6. [Обложки (art_id и размеры)](#6-обложки-art_id-и-размеры)
7. [Страница лейбла/автора (`/music`)](#7-страница-лейбла-автора-music)
8. [Бесплатное скачивание (name-your-price)](#8-бесплатное-скачивание-name-your-price)
9. [Формат `download_page` и `digital_items`](#9-формат-download_page-и-digital_items)
10. [Купленные релизы (fan collection)](#10-купленные-релизы-fan-collection)
11. [Качество аудио](#11-качество-аудио)
12. [Лицензии Creative Commons](#12-лицензии-creative-commons)
13. [Сетевые особенности и устойчивость](#13-сетевые-особенности-и-устойчивость)

---

## 1. Общая картина

Bandcamp отдаёт обычный HTML, в который встроены данные в нескольких местах:

| Что | Где | Формат |
|-----|-----|--------|
| Метаданные релиза | `<script data-tralbum="...">` | JSON (HTML-escaped) |
| Schema.org | `<script type="application/ld+json">` | JSON |
| Треки и их качество | внутри `data-tralbum` → `trackinfo[]` | JSON |
| Список релизов лейбла | `<ol id="music-grid">` + `data-client-items` | HTML + JSON |
| Информация о лейбле | `<script data-band="...">` | JSON |
| Скачивание | страница `/email_download` → `download_page` → `digital_items` | JSON |

Все запросы выполняются с обычными заголовками браузера. Ключевая особенность —
корректный TLS-отпечаток (см. [§13](#13-сетевые-особенности-и-устойчивость)).

---

## 2. Определение типа страницы

В `<head>` есть мета-тег:

```html
<meta property="og:type" content="album">   <!-- album | song | band -->
```

* `album` — страница альбома.
* `song` — страница отдельного трека.
* `band` — страница лейбла/автора.

Если значение отсутствует или иное — страница не поддерживается.

---

## 3. Страница альбома/трека (`data-tralbum`)

Атрибут `data-tralbum` содержит JSON-объект (HTML-escaped, `&quot;` и т.п.).
После HTML-раскодирования получаем объект со следующими значимыми полями:

```jsonc
{
  "id": 123456789,
  "item_type": "album",          // или "track"
  "art_id": 987654321,           // может отсутствовать
  "artist": "Исполнитель",
  "album_release_date": "2023-05-01",
  "current": {
    "title": "Название",
    "release_date": "2023-05-01",
    "publish_date": "2023-04-30",
    "type": "album",
    "id": 123456789,
    "hasAudio": true,
    "is_purchased": false,
    "freeDownloadPage": "/album/...?download=1"  // если доступно без почты
  },
  "trackinfo": [
    {
      "duration": 213.5,
      "track_num": 1,
      "title": "Трек 1",
      "lyrics": "текст песни (опц.)",
      "file": {
        "mp3-128": "//f4.bcbits.com/stream/.../mp3-128/.../track.mp3"
      }
    }
  ],
  "url": "https://artist.bandcamp.com/album/name"
}
```

Важные нюансы:

* `file.mp3-128` может начинаться с `//` (без схемы) — добавляем `https:`.
* Иногда JSON Timestamps в `url` склеены некорректно: `url: "http://x" + "/album/y"`.
  Bandcamp-страница содержит баг форматирования; парсер должен аккуратно
  склеивать такие строки (см. `FixJson` в референсе).
* У некоторых альбомов нет `art_id` — обложка отсутствует.
* `trackinfo[].file` может отсутствовать у пред-релизных треков — такие треки
  пропускаем (недоступны).
* У страницы трека `track_num` может быть `null` — трактуем как 1.

---

## 4. Блок `ld+json` (schema.org)

В `<head>` (первый `script[type="application/ld+json"]`) лежит объект
schema.org `MusicAlbum`/`MusicRecording`:

```jsonc
{
  "@context": "https://schema.org",
  "@type": "MusicAlbum",
  "@id": "https://artist.bandcamp.com/album/name",
  "name": "Название альбома",
  "keywords": ["tag1", "tag2"],        // жанры/теги
  "description": "Описание релиза...",
  "creditText": "Авторство/кредиты...",
  "byArtist": { "@name": "Исполнитель" },
  "albumRelease": [ /* массив релизов с offers */ ],
  "inAlbum": { /* для трека — ссылка на альбом */ },
  "offers": { "price": 0.0, ... }       // цена (0.0 = бесплатно)
}
```

* `offers.price == 0.0` → релиз бесплатный (name-your-price).
* `description` + `creditText` → полный текст для `info.txt`.
* `keywords` → жанр/теги.
* `albumRelease[]` — массив; для страницы трека нужно выбрать объект, чей
  `@id` совпадает с `@id` страницы, чтобы скачать именно открытый релиз.

---

## 5. Поток 128 kbps (`mp3-128`)

* Каждый трек несёт `file["mp3-128"]` — прямой URL на MP3 128 kbps.
* Это **не** оригинальное качество; для бесплатных релизов оригинальное
  качество (FLAC и др.) доступно только через email-download (см. §8).
* Поток можно скачивать напрямую без почты, многопоточно и с докачкой.

---

## 6. Обложки (art_id и размеры)

URL обложки строится из `art_id`:

```
https://f4.bcbits.com/img/a/{art_id:010d}_{size}.{ext}
```

где `{art_id:010d}` — art_id, дополненный нулями слева до 10 знаков.

### Размеры (суффиксы)

Bandcamp отдаёт несколько предсгенерированных размеров. Подтверждено на разных
страницах:

| Суффикс | Примерный размер | Примечание |
|---------|------------------|------------|
| `_10`   | ~120 px          | миниатюра |
| `_2`    | ~350 px          | средний |
| `_7`    | ~700 px          | большой |
| `_0`    | оригинал         | **то, что мы скачиваем** |

Расширение (`.jpg`, `.png`, `.webp` и т.д.) **не фиксировано**: один и тот же
art_id может отдаваться в разных форматах. Поэтому:

* Оригинал всегда `_0.ext`.
* **Тип файла определяем по сигнатуре (magic bytes), а не по расширению**
  (см. модуль `artwork`). Это исправляет баг, когда всё сохраняется как `.jpg`.

### Обложки треков

Если у трека есть собственная обложка, её art_id отличается от album art_id.
Сравнение art_id позволяет определить, что обложка трека отличается.

### Дополнительная полиграфия

На странице релиза могут быть дополнительные изображения (в `trackinfo`,
в `data-tralbum`, в `og:image`, в блоках `tralbum`). Их art_id/URL собираем и
по желанию пользователя скачиваем.

---

## 7. Страница лейбла/автора (`/music`)

Полный список релизов — именно на `author.bandcamp.com/music`, а не на главной.

```html
<script data-band="{...json...}"></script>
<ol id="music-grid" data-client-items="[{...}]">
  <li data-item-id="album-123456" data-band-id="42" style="...">
    <a href="/album/name">...</a>
  </li>
  ...
</ol>
```

* `data-band` → информация о лейбле (`local_url`, имя и т.п.).
* `ol#music-grid > li`:
  * `data-item-id` = `type-id` (например `album-123`).
  * `data-band-id` — id лейбла.
  * `a[href]` — относительный URL релиза.
  * `li`, у которых в `style` есть `display:none`, пропускаем.
* `data-client-items` (HTML-escaped JSON) содержит дополнительные релизы,
  которых нет в статичном HTML. У них поле `page_url` (нормализуем в `url`).
* Относительные URL (`/album/...`) превращаем в абсолютные через `local_url`.
* Если у автора единственный альбом, `/music` может редиректить на страницу
  альбома — это распознаётся по наличию `div#discography` и `href="/album/..."`.

---

## 8. Бесплатное скачивание (name-your-price)

Два случая:

1. **`current.freeDownloadPage` присутствует** — скачивание **без почты**.
   Идём прямо на `freeDownloadPage` (см. §9).
2. **`offers.price == 0.0`, но `freeDownloadPage` нет** — требуется email.
   POST на `/email_download`:

   ```
   POST https://artist.bandcamp.com/email_download
   Content-Type: application/x-www-form-urlencoded

   encoding_name=none
   &item_id={current.id}
   &item_type={current.type}      // album | track
   &address={одноразовая@почта}
   &country={country}
   &postcode={postcode}
   ```

   Ответ JSON: `{ "ok": true, ... }`. Затем Bandcamp присылает письмо с
   download-ссылкой на одноразовую почту (см. модуль `mail`).

### Одноразовая почта

* Freecamp поддерживает **несколько** провайдеров (GuerillaMail, mail.tm,
  1secmail и др.) и **проверяет их доступность** перед началом скачивания.
* На **каждый трек** запрашивается **своя** почта и своя download-ссылка —
  бесплатные релизы бывают доступны **по трекам**, а не целиком.
* Скачивание треков идёт **многопоточно** (несколько почт/писем параллельно).
* Письмо от `noreply@bandcamp.com` с темой, содержащей `download`, содержит
  ссылку `<a href="...">`. Извлекаем её и переходим к §9.

---

## 9. Формат `download_page` и `digital_items`

Страница скачивания (после email или `freeDownloadPage`) содержит:

```html
<div id="pagedata" data-blob="{...json...}"></div>
```

`data-blob` → JSON:

```jsonc
{
  "digital_items": [
    {
      "type": "album",            // или "track"
      "item_id": 123456789,
      "downloads": {
        "flac":     { "url": "https://.../download/..." },
        "mp3-v0":   { "url": "..." },
        "mp3-320":  { "url": "..." },
        "aac-hi":   { "url": "..." },
        "vorbis":   { "url": "..." },
        "alac":     { "url": "..." },
        "wav":      { "url": "..." },
        "aiff-lossless": { "url": "..." }
      }
    }
  ]
}
```

Соответствие форматов (ключ `downloads` ↔ человекочитаемое имя):

| Ключ | Формат |
|------|--------|
| `flac` | FLAC |
| `mp3-v0` | MP3 V0 |
| `mp3-320` | MP3 320 |
| `aac-hi` | AAC |
| `vorbis` | Ogg Vorbis |
| `alac` | ALAC |
| `wav` | WAV |
| `aiff-lossless` | AIFF |

Ссылка `downloads[format].url` — на ZIP-архив (для альбома) или файл.
Если скачивание по ссылке не удалось, есть **fallback**:
`/download/` → `/statdownload/`, из ответа извлекается `"retry_url":"..."`.

После скачивания ZIP альбома распаковываем и удаляем архив.

---

## 10. Купленные релизы (fan collection)

Если `current.is_purchased == true`, скачивание идёт через fan collection:

```
POST https://bandcamp.com/api/fancollection/1/search_items
{ "fan_id": <id>, "search_key": <title>, "search_type": "collection" }
```

Ответ содержит `tralbums[]` и `redownload_urls[]`. Сопоставляем
`{tralbum_type}:{tralbum_id}` с нужным релизом, берём
`redownload_urls[{sale_item_type}{sale_item_id}]` и переходим к §9.

Требуется cookie/identity пользователя (см. §13).

---

## 11. Качество аудио

* На **странице альбома** качество часто **некорректно** — игнорируем.
* На **странице трека** качество указано для конкретного трека — берём его.
* Формат: `44.1 kHz / 16 bit`, `48 kHz / 24 bit`, `96 kHz / 24 bit` и т.п.
* Если качество не указано — `Unknown Parameters`.
* По альбому показываем **диапазон**, фактически найденный в треках
  (например `44.1–48 kHz / 16–24 bit`).

---

## 12. Лицензии Creative Commons

Лицензия может быть указана на уровне альбома и/или трека. Источники:

* `ld+json` → `license` (URL к rdf).
* Текст/кредиты на странице.
* Метаданные релиза.

Распознаём URL Creative Commons и выводим тип лицензии целиком + значок `CC`.

---

## 13. Сетевые особенности и устойчивость

* **TLS-отпечаток.** Bandcamp за Cloudflare; «непохожий» TLS-отпечаток может
  приводить к блокировкам. Freecamp использует `rustls` с современным набором
  шифров; при проблемах — переключение cipher suites (см. референс с
  `ECDHE+AESGCM` и т.п.).
* **Ретраи.** Экспоненциальный backoff (как `Retry(total=10, backoff_factor=10,
  backoff_max=60)`), ретраи на GET и POST.
* **429 Too Many Requests.** Обрабатываем отдельно, с паузой и повтором.
* **Cookies/identity.** Для купленных релизов нужны cookie-файл (Netscape) или
  `identity`-cookie.
* **User-Agent.** Используем актуальный браузерный UA.
* **Кодировки.** Страницы в UTF-8; при отклонениях — `encoding_rs`.

---

## Источники (для разработчиков, не для включения в публичный код)

При написании сетевого слоя Freecamp изучались (только в ознакомительных целях)
существующие сторонние клиенты Bandcamp. Код Freecamp написан с нуля на Rust и
не содержит производного кода из этих проектов.