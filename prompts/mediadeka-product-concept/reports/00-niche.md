# Контроль нишевого трека

Ожидание — найти запись с 1–99 воспроизведениями на одном сервисе, повторить lookup по ID, сравнить с независимым поиском. Результат PASS по выбору корпуса. В момент запроса у Ritual Traps два подписчика и пять воспроизведений этой записи на Audius. Это разные метрики. Флаг artwork означает наличие поля, без проверки пикселей. Заголовки «14 - Echolalia.mp3» и «Echolalia.mp3» отличаются. В отсутствие общего ID результат поиска iTunes оставляем кандидатом. Дефектом UI этот опыт не является. Только HTTP-метаданные, без ключей. Audius использован для подбора данных, добавлять его в обязательные зависимости не требуется.

```jsonl
{"time": "2026-12-26T09:20:00.899469+04:00", "ms": 286, "url": "https://api.audius.co/v1/tracks/search?query=Echolalia&limit=20", "http": 200, "result": [["ZZW5y", "Echolalia (feat. Sel Balamir)", "Fu_k The Zeitgeist", 21, true], ["qGXwKQP", "14 - Echolalia.mp3", "Ritual Traps", 5, true]]}
{"time": "2026-12-26T09:20:01.663119+04:00", "ms": 763, "url": "https://api.audius.co/v1/tracks/qGXwKQP", "http": 200, "result": ["14 - Echolalia.mp3", 5, "Ritual Traps", 2]}
{"time": "2026-12-26T09:20:02.284948+04:00", "ms": 621, "url": "https://itunes.apple.com/search?term=Ritual+Traps+Echolalia&entity=song&limit=5", "http": 200, "result": [["Ritual Traps", "Echolalia.mp3"]]}
```
