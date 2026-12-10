---
id: research.local-first-recommendations
status: proposed
type: research
sources:
  - app2/src/music/recommendations/ranking.rs
  - app2/src/music/recommendations/wave.rs
depends_on:
  - media.recommendations
  - integrations.listenbrainz
---

# Intelligent Recommendation Engine

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-intelligent-recommendation-engine-d509d03c5ed5). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

| Подход | Решение |
| --- | --- |
| Локальная история и собственный отзыв | P0: существующие Taste, hybrid, ежедневные снимки и Wave; предсказуемая работа без аккаунта и доступных кандидатов; осторожная обработка sparse data |
| [ListenBrainz collaborative API](https://listenbrainz.readthedocs.io/en/latest/users/api/recommendation.html) | P1: экспериментальный источник кандидатов. Сопоставлять подтверждённую версию и playable source. 204/ошибка/отзыв оставляют локальный результат; по умолчанию никаких POST |
| [Last.fm artist.getSimilar](https://www.last.fm/api/show/artist.getSimilar), [условия](https://www.last.fm/api/tos) | P1/P2: отдельный кандидат похожего артиста, не персональный score или источник музыки |
| [Madok.Media Wave](https://github.com/dok2d/Madok.Media/blob/4b9b4c6cff233a975acb2e3c0ae277efa025fff2/internal/catalog/wave.go) и [similarity](https://github.com/dok2d/Madok.Media/blob/4b9b4c6cff233a975acb2e3c0ae277efa025fff2/internal/catalog/similarity.go) | Идеи bounded pools, fatigue/novelty, top-k и кэш. Не копировать код, веса, инфраструктуру или принимать 200 измерений как обязательные |
| Локальный DSP/эмбеддинги | ADR-016: libmpv decoded PCM → независимый bounded worker Rust. [Symphonia](https://github.com/pdeljanov/Symphonia) резерв, [RustFFT](https://github.com/ejmahler/RustFFT) после измерения; отдельно проверить [условия Essentia и моделей](https://essentia.upf.edu/licensing_information.html) |

В PR #113 `Snapshot::load` преобразует provider likes в TasteEvent после scope/binding, но не проверяет разрешённое назначение. Общий purpose gate до Taste, кандидатов, explain и снимков; локальный play/skip не считать завершённым только по Started и не дублировать при повторе. Кэшировать возможные признаки по fingerprint + версии анализатора, отбрасывать NaN/тишину/неполные фрагменты, UI и аудиопоток не выполнять вычисления. 50k × 200 × f32 — около 40 МБ без метаданных; ANN/ML не P0.

ListenBrainz пример score 9.345, а hybrid принимает (0,1]; прямое соединение теряет кандидатов, к тому же picks_for_day пока передаёт пустое сопоставление. Локально нормализовать ordinal rank/percentile либо [RRF](https://cormack.uwaterloo.ca/cormack/cormacksigir09-rrf.pdf); это не вероятность или confidence. Не использовать score при отсутствии значения, конфликте версии, истёкшем согласии. Дневной снимок стабилен для профиля/дня/области до явного обновления; при доступности перепроверить source resolver.

**TIM-188/84/85/86/114/141/171:** offline цепочка история → подборка → очередь → обратная связь; равенство локальных rank/reasons с запрещённым provider cache и без него, никакой отправки по умолчанию; chronological holdout с зафиксированной доступностью на момент T, candidate recall отдельно от NDCG/Recall@20, diversity/repeats, RSS/P95. Не обещать улучшение до A/B на том же наборе; существующие задачи анализа TIM-56/133 и TIM-141, новых двигателей/индексов нет.
