# Bandcamp parser fixtures (Stage 3A)

Sanitized offline fixtures retrieved 2026-12-10 from the Stage 3A supplied
URLs only (no cookies/session, public pages). Each album/track fixture
contains the verbatim `data-tralbum` and `ld+json` payloads plus trimmed
visible-text excerpts (licence link, buy button). Stream-URL expiry
parameters (`ts`/`t`/`token`) and `freeDownloadPage` signatures (`fsig`)
were redacted; all other payload bytes are unchanged (verified by
JSON equality modulo those redactions and `file` URL values).

| Case | Fixture | Source page type |
|---|---|---|
| S1 | `S1.html` | album, PWYW 0, CC album-wide |
| S2 | `S2.html` | VA album, per-track licences |
| S4 | `S4.html` | album, PWYW min 22 |
| S4p | `S4p.html` | free album + physical packages |
| S4pp | `S4pp.html` | paid album, 2 free tracks |
| S4x | `S4x.html` | free-priced album, partial streams |
| S5 | `S5.html` | PWYW with minimum 5 |
| S6 | `S6.html` | paid album, partial streaming |
| S7a | `S7a.html` | album, hidden bonus in download (about text) |
| S7b | `S7b.html` | album, explicit track_num 12 |
| S8a–S8f | `S8a.html` … `S8f.html` | albums with/without physical packages |
| S10a–S10c | `S10a.html` … `S10c.html` | CD/cassette-only digital offers |
| S11a | `S11a.html` | one-track album |
| S11b | `S11b.html` | standalone track page |
| S13a | `S13a.html` | subscriber-only album (`tralbum_subscriber_only`) |
| S14 | `S14.html` | per-track free, no album digital offer |
| S15 | `S15.html` | incomplete pre-order (1/7 tracks) |
| TS1a/TS1b | `TS1a.html`, `TS1b.html` | S1 track pages (info text; no-audio track) |
| TS2a/TS2b | `TS2a.html`, `TS2b.html` | S2 track pages (CC vs exception) |
| TS4a | `TS4a.html` | S4 track page (free indication) |
| TS4pp12 | `TS4pp12.html` | S4++ free track page |
| TS14a | `TS14a.html` | S14 free track page |
| TS4pa/TS4pb | `TS4pa.html`, `TS4pb.html` | S4+ Alter track pages (paid per-track) |
| S12 | `S12-collection.html` | public collection, identity/order only |
| S16 | `S16-search-items.json` | `search_items` response (sanitized live public probe, Stage 5B.3; signed URLs redacted, track entry synthesized — see `_note` in the file) |
| S13b | `S13b-subscribe.html` | subscribe landing excerpt (public) |
| S13p | `S13p-merch.html` | merch grid excerpt |

Unavailable / not fixture-verifiable: S13c (same subscribe landing as
S13b — root page serves identical subscribe content), authenticated
collection download links (public view has none), per-track artwork
(no supplied case exposes a distinct track `art_id` in its current
payload), structured sample-rate/bit-depth (absent from all payloads).
