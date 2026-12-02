---
id: gui.interaction
status: implemented
type: architecture
sources:
  - app2/src/ui/player.rs
  - app2/src/ui/history.rs
  - app2/src/ui/settings.rs
  - app2/src/ui/workspace/scrolling.rs
  - app2/src/ui/components/scrollbar.rs
  - app2/src/ui/components/slider.rs
  - app2/src/ui/design_system/controls.rs
  - app2/src/ui/design_system/materials.rs
  - app2/src/ui.rs
  - app2/src/ui/lyrics.rs
  - app2/src/ui/fluid_glass/preview.rs
  - app2/src/ui/fluid_glass/graphics.rs
depends_on:
  - runtime.executors
used_by:
  - quality.quality-gates
---

# Взаимодействие и циклы отрисовки

## Responsibility

Не будить скрытое или неактивное окно декоративными циклами и не выполнять
транспортные команды на каждое движение указателя.

## Invariants

- В `--visual` полоса прокрутки достигает покоя после удержания, затухания,
  при неподвижном смещении и указателе за пределами полосы. Capture-проверка
  округляет остаточную погрешность прозрачности до значения покоя. После
  отрисовки страница без видимой полосы сразу считается неподвижной.
- Средняя кнопка: отпускание всегда завершает autoscroll, даже без движения;
  потеря активации и скрытие окна также останавливают прокрутку.
- Кадры skeleton, иконок, приветствия и текста запрашиваются только при
  видимом и активном окне.
- Живой предпросмотр Fluid Glass не анимируется при неактивном окне; при
  возврате активации `cx.notify` перерисовывает карточку.
- Перетаскивание громкости обновляет транспорт напрямую и не публикует
  checkpoint очереди и media snapshot на каждое движение.
- Материал Emissive задаёт цвет активных глифов, меток, маркера выбранной
  вкладки, включённого переключателя и заполненной части ползунка. Для глифов,
  меток и маркера действует акцент палитры. Переключатель и ползунок сохраняют
  нейтральный цвет редакционных контролов. В режиме повышенной контрастности
  действует `contrast::ACCENT`.
- Скрытые представления не держат бесконечные таймеры и 33-мс циклы.
- Windows-пакет загружает встроенные стадии Fluid Glass только при полном
  совпадении переведённого HLSL и точек входа. При отказе устройства кадр
  строится штатным путём из WGSL. [Проверка Direct3D](../quality/quality-gates.md).

### Обход фокуса в истории

Tab и Shift+Tab обходят строку, команду обложки, ссылку трека и ссылки
исполнителей в порядке их отображения. На границе видимой области история
прокручивает список до соседней строки перед переносом фокуса. Переход между
контролами строки сохраняет прокрутку, пока её интерактивная часть полностью
видна. Если в области списка виден только календарный заголовок, История
сначала показывает контролы строки. Если соседней остановки в истории нет, действует
обычный обход окна GPUI. При загрузке новых записей идентификатор записи
сохраняет остановки фокуса и привязку прокрутки для уже загруженных строк.
Стрелки, Home и End действуют при фокусе самой строки.

## Data Flow

```mermaid
flowchart LR
    Drag[Pointer input] -->|volume| Transport[playback.set_volume]
    Drag -->|autoscroll| Scroll[workspace scroll]
    Active[Window active/visible] --> Frames[skeleton, icons, lyrics, preview]
    Hidden[Window hidden/inactive] --> Stop[no animation frames]
```

## Implementation

- `app2/src/ui/player.rs`
- `app2/src/ui/workspace/scrolling.rs`
- `app2/src/ui.rs`
- `app2/src/ui/lyrics.rs`
- `app2/src/ui/fluid_glass/preview.rs`

## Constraints

- Пользовательские действия не должны ждать анимацию.
- При возврате окна состояние синхронизируется с текущей позицией.
