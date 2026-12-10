---
id: notes.astra-recommendations
status: active
type: handoff
sources:
  - v2-docs/WORK-STATUS.md
related:
  - media.recommendations
  - media.taste-profile
  - gui.musicscope-ux
---

# Рекомендации, миксы и волна

## Что изменилось

- **Качество:** история и сохранённые лайки участвуют в профиле вкуса; зачтены отдельные исполнители в коллаборациях и пропусках. Старые связи между артистами затухают, «Открытие» не подписывает уже знакомый вариант записи, а при пополнении очереди учитываются исполнители последних 20 записей без жёсткого запрета повторов.
- **Объяснения и обратная связь:** показана конкретная известная подборка или сервис; причина по истории требует фактов прослушивания. Устаревший клик не сохраняет реакцию для прежнего трека; отмена уже снятой отметки не сбрасывает видимый список.
- **Миксы и волна:** локальный микс сохраняется в исходном MusicScope; живая волна пробует ещё одну партию, если непустая партия не принесла новых треков. В компактном окне очередь не перекрывает статус станции из «Для вас», а при явном открытии очереди из контекстного радио корректно передаётся фокус.
- **Главная:** продолжение и закреплённое выше рекомендаций; при обновлении полки не пропадают без причины. Карточки переносятся в узком окне и используют устойчивые идентификаторы; действия повтора озвучивают площадку.

Не входит в готовый объём: ежедневные снимки и их интеграция в Home, полные матрицы вариантов радиоподбора и настроения, гибрид с акустическим индексом. Связанные карточки: TIM-84, TIM-85, TIM-86, TIM-87, TIM-137, TIM-171 и TIM-114.

Контракты: [рекомендации](../media/recommendations.md), [профиль вкуса](../media/taste-profile.md), [MusicScope и Home](../gui/musicscope-ux.md).

## Реестр отдельных изменений

Оригинальные заголовки Git сохранены, чтобы каждое изменение можно было найти по SHA. Для коротких записей без явного номера карточки основной контекст указан выше.

| Коммит | Изменение | Linear |
| --- | --- | --- |
| [`570717de`](https://github.com/starsinc1708/mediadeka/commit/570717ded7bc551172cb4c70dc0dd7c947231eb7) | UI Home: keep saved shelves stable and suppress exact duplicate picks | — |
| [`2a3a2091`](https://github.com/starsinc1708/mediadeka/commit/2a3a2091b3c6f918ca3804819b8d847d32b73044) | UI clarify recommendation feedback states and group integration keyboard order | — |
| [`9c661a9d`](https://github.com/starsinc1708/mediadeka/commit/9c661a9dfb6a872d6c7cc8f37c8582edd0eec10e) | UI Home: expose real recommendation reasons and feedback in For You | — |
| [`c36aff08`](https://github.com/starsinc1708/mediadeka/commit/c36aff08036dffd3389e551baa570f4b1f27ead0) | UI Home: save a finite local-file mix as a real library playlist | — |
| [`d2a8af69`](https://github.com/starsinc1708/mediadeka/commit/d2a8af694701a317360f7578f2c431c0068ebbfa) | UI Home: distinguish active Wave and radio from recommendation loading | — |
| [`83f0f40e`](https://github.com/starsinc1708/mediadeka/commit/83f0f40efea3bb237e3119ea77b2633e64ba028b) | TIM-84: isolate recommendation fallback failures by exact profile | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`738cc250`](https://github.com/starsinc1708/mediadeka/commit/738cc250ad00ffec40520175f3348db50cfeb87e) | TIM-87 Keep focus on the Home mode selector after content actions | [TIM-87](https://linear.app/timofey-argus/issue/TIM-87) |
| [`c5cbd854`](https://github.com/starsinc1708/mediadeka/commit/c5cbd8543ead1c751a1ced106be85272a88a4080) | Apply artist proximity across recommendation batches | — |
| [`8309d9a6`](https://github.com/starsinc1708/mediadeka/commit/8309d9a6a0cb61d8fc5a0aa04d70de882025b1f9) | TIM-87 Keep the current shelf page when reselecting its active filter | [TIM-87](https://linear.app/timofey-argus/issue/TIM-87) |
| [`e780563d`](https://github.com/starsinc1708/mediadeka/commit/e780563dd4cc668d48933e24e261ba7fa387eec3) | TIM-84 Keep individual artist credits on explicit skips | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`448991dd`](https://github.com/starsinc1708/mediadeka/commit/448991dd1f484cd54b184eb32a8407c79b9ed6b8) | TIM-87 Show pending sources alongside visible overview shelves | [TIM-87](https://linear.app/timofey-argus/issue/TIM-87) |
| [`e436c760`](https://github.com/starsinc1708/mediadeka/commit/e436c7602f3172536c9b3cf47067be5396832dc1) | TIM-84 Feed cached account likes into Taste Profile | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`a3c1e5ac`](https://github.com/starsinc1708/mediadeka/commit/a3c1e5acccf1a83ff8d88a8be69ee4c0f287c406) | TIM-125 Separate implemented Home modes from persisted recommendation snapshots | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`3f9598eb`](https://github.com/starsinc1708/mediadeka/commit/3f9598ebfb2e83198cdca6be27e38bc53ce0ee01) | TIM-87 Keep For You card focus tied to the station or mix | [TIM-87](https://linear.app/timofey-argus/issue/TIM-87) |
| [`16dcb7b8`](https://github.com/starsinc1708/mediadeka/commit/16dcb7b8f5696c5953b67ddbe5c060a3bf30b601) | TIM-84 Require listening evidence for co-listening reasons | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`34df517e`](https://github.com/starsinc1708/mediadeka/commit/34df517e8ddf462f13ccea50951d021cde6d0b24) | TIM-87 Separate overview shelf controls for profiles of the same provider | [TIM-87](https://linear.app/timofey-argus/issue/TIM-87) |
| [`61fb695a`](https://github.com/starsinc1708/mediadeka/commit/61fb695a2f13a0986c7d40177eadf15df816478b) | TIM-84: suppress discovery explanations for recognized recording aliases | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`fb920157`](https://github.com/starsinc1708/mediadeka/commit/fb9201572d8cb9313a0994fe7d83179bc75f2438) | Keep SoundCloud activity identities distinct from home shelves | — |
| [`bf7168f8`](https://github.com/starsinc1708/mediadeka/commit/bf7168f87a9f473441cac294d59a3d0d51519293) | TIM-84: sample local recommendations from one database snapshot | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`43bb405d`](https://github.com/starsinc1708/mediadeka/commit/43bb405d6ebb84cf21c20e111139015352dfc2c2) | Keep For You service actions at narrow widths | — |
| [`8be33060`](https://github.com/starsinc1708/mediadeka/commit/8be330605508bf99f7a8a8e796edeb8ea7f2d347) | TIM-84: show the known provider for native recommendation reasons | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`744282d8`](https://github.com/starsinc1708/mediadeka/commit/744282d860c992f1417386d6f34547d50f5eab9e) | Keep Home pins keyed by their pinned object | — |
| [`928f9881`](https://github.com/starsinc1708/mediadeka/commit/928f98812bab4f815e9137dd9537ab15ae01cbbf) | TIM-84: reject stale recommendation reactions in both surfaces | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`2729dc35`](https://github.com/starsinc1708/mediadeka/commit/2729dc35c5c9ab7c08fe912d702492203aae25f7) | Keep recent Home tracks keyed by their history identity | — |
| [`4e5b0c66`](https://github.com/starsinc1708/mediadeka/commit/4e5b0c66eca84db91c6069d17bbe6d54c77d2287) | Keep loaded recommendation feedback when an undo is already settled | — |
| [`2ba24835`](https://github.com/starsinc1708/mediadeka/commit/2ba24835ff7e82b46cdf2f193faae0e4d21aa07e) | Name the provider in Home feed recovery actions | — |
| [`2334da13`](https://github.com/starsinc1708/mediadeka/commit/2334da13507b6d8581d1fb26ef06f77893ee5398) | TIM-84: carry artist diversity across recommendation batches | [TIM-84](https://linear.app/timofey-argus/issue/TIM-84) |
| [`392c235c`](https://github.com/starsinc1708/mediadeka/commit/392c235c22b1d746f0cc14fd559d66aef8935fc0) | Keep station launch status visible in compact For You | — |
| [`bc67ba4b`](https://github.com/starsinc1708/mediadeka/commit/bc67ba4b64830909f6b91c2e1d5ca67302143e53) | TIM-86 Retry one live wave batch when it yields no new tracks | [TIM-86](https://linear.app/timofey-argus/issue/TIM-86) |
| [`dc7973ab`](https://github.com/starsinc1708/mediadeka/commit/dc7973abd2136c6e027202cafd4f7e805a01ec47) | Move focus into the compact queue when starting contextual radio | — |
| [`8fd4e4c1`](https://github.com/starsinc1708/mediadeka/commit/8fd4e4c123818471e8111aa11e14655ec81b1a4d) | Keep local mix saving in the MusicScope that generated it | — |
| [`ea36a19c`](https://github.com/starsinc1708/mediadeka/commit/ea36a19caf1678a4667dc4afd7f2450a469de84a) | Preserve pair recency in taste profile similarity | — |
