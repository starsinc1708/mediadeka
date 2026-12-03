# Граф архитектурных зависимостей

```mermaid
flowchart TD
    overview[architecture.overview]
    boundaries[architecture.module-boundaries]
    model[architecture.model]
    executors[runtime.executors]
    shutdown[runtime.graceful-shutdown]
    database[persistence.database]
    pendingLike[decision.pending-like-intent]
    cache[cache.architecture]
    provider[integrations.provider-contract]
    auth[integrations.authentication]
    http[integrations.http-transport]
    soloist[integrations.soloist]
    credentials[security.credentials]
    library[media.local-library]
    android[media.android-playback]
    androidSession[decision.android-media-session]
    video["media.local-video · файлы и TorrServer"]
    navigation[gui.navigation]
    interaction[gui.interaction]
    gates[quality.quality-gates]
    testing[quality.testing-strategy]
    orchestration[quality.agent-orchestration]
    directive[quality.engineering-directive]

    overview --> boundaries
    overview --> model
    boundaries --> model
    overview --> executors
    shutdown --> executors
    shutdown --> database
    pendingLike --> shutdown
    pendingLike --> database
    cache --> database
    cache --> auth
    auth --> http
    auth --> credentials
    http --> credentials
    soloist --> credentials
    credentials --> database
    library --> database
    library --> executors
    androidSession --> android
    video --> executors
    video --> database
    video --> interaction
    navigation --> executors
    navigation --> database
    navigation --> boundaries
    interaction --> executors
    interaction --> provider
    interaction --> database
    provider --> boundaries
    testing --> executors
    testing --> video
    testing --> interaction
    gates --> testing
    gates --> interaction
    directive -.-> gates
    orchestration --> directive
    orchestration --> gates
```

Пунктирные обратные связи вычисляются из `depends_on` спецификаций; `used_by` в
метаданных документов дублирует их для навигации в GitHub и IDE.
