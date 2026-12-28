# ARCHITECTURE.md — Архитектура IntentShift

## 1. Принципы

1. **Ядро не знает про окна, рабочий стол, мышь и системный ввод.** `intentshift-core` — чистые функции и детерминированные модели над строками. Никакого `unsafe` в ядре, никакой сети, никакой файловой системы во время работы.
2. **Безопасность проверяется до чтения текста и ещё раз непосредственно перед записью.** Ни одно решение языковой модели не может переопределить политику безопасности поля или защиту технического фрагмента.
3. **Разделение решений:** (a) исправление уже набранного диапазона, (b) рекомендация раскладки для продолжения набора. Второе может быть выполнено, когда первое отвергнуто, только если рекомендация независимо уверенна; неуверенность всегда ведёт к `KeepUnchanged` без переключения.
4. **Оптимистическая конкурентность вместо слепого ввода.** Любая замена привязана к точному снимку (`target`, `context`, `version`, выделение/курсор, `expected_original`). Изменение хоть одного элемента отменяет действие — без повторов вслепую.
5. **Общий алгоритм и контракт адаптера тестируются на всех трёх ОС с первого дня.** Платформенные адаптеры реализуют единый контракт возможностей и честно сообщают об отсутствии возможности (`UnsupportedCapability`).

## 2. Структура workspace

Создаются только реально используемые пакеты, без пустых каркасов ради дерева каталогов (glob-шаблоны в `Cargo.toml` `members` не используются — только явные пути):

```text
crates/
  core/            # intentshift-core: layout, protect, safety, smart, dict/ngrams/morph, types
  platform/        # intentshift-platform: TextAdapter trait, SessionController, mock, hotkeys, stats, profiles
platforms/
  windows/         # intentshift-windows: Win32 adapter, layout switch, context probing, owned fixtures
benchmarks/
  cli/             # intentshift-bench: CLI benchmark and synthetic evaluation harness
dictionaries/      # Versioned immutable base word lists bundled with the binary (provenance documented)
models/            # Future versioned model weights (only after M3 proves A/B/C benefit)
training/          # Offline Python/PyTorch tooling (development only, never part of runtime)
packaging/         # Future Windows portable/installer scripts and manifests
tests/             # Cross-crate fixtures (expected strings live here, never in engine lookup tables)
assets/brand/      # Original vector mark for light/dark backgrounds
docs/adr/          # Architecture Decision Records
```

Выделение дополнительных crates (`language`, `correction`, `dictionary`, `tinyml`, `personalization`, `settings`, `ffi`) выполняется **только при реальной необходимости** (рост времени перекомпиляции, независимая поставка или изоляция FFI), а не заранее. Стартовый состав из четырёх пакетов (`core`, `platform`, `platforms/windows`, `benchmarks/cli`) зафиксирован в bootstrap-коммите M0.

## 3. Поток данных и жизненный цикл контекста

```text
User action (hotkey / trigger)
        |
        v
[Adapter::inspect_before_read]   <-- NO text read; queries window/desktop/field kind/focus/IME state
        |
        v
[evaluate_context(permission)] --deny--> Return RunOutcome::Denied(reason). Drop everything.
        | allow (for this Intent: ForceConvert / ManualSmart / AutomaticTrigger)
        v
[Adapter::read_verified]         <-- Bounded fragment (<= MAX_FRAGMENT_BYTES = 32 KiB)
        |                          plus cursor/selection in UTF-16, version, current LayoutId
        v
[Core: policy & protected spans] <-- mark protected technical spans FIRST (never changed in smart/auto)
        v
[Core: candidates & scoring]     <-- lexicon, morphology, char n-grams 2-5, neighbor/context,
        |                          (later M5: bounded personal stats, M3: optional TinyML if proven)
        v
[Core: threshold & margin]       <-- abstain if short/ambiguous/low margin; suggest in M6+
        |
        v
[Decision { action, next_layout, confidence, reason }]
        |
        v
[SessionController::apply_decision]
        |-- check caps & pre-context permission again
        |-- Adapter::verify_still_current(range, expected_original, version, focus, layout)
        |-- Adapter::replace_range_verified(replacement)  (exact range only, NO clipboard, NO Backspace loop)
        |-- optional Adapter::switch_layout(next_layout)   (separate result: failure reported, not blind reverted)
        |-- store at most ONE in-memory EditReceipt for undo
```

Этот поток прямо отражён в `SessionController::execute` (`crates/platform/src/lib.rs`):
- `Phase 1`: `inspect_before_read` → `pre.permission(&settings)` → если `!perm.allows(intent)`, немедленно возвращается `RunOutcome::Denied { reason }`. **Текст не читается.**
- `read_verified` вызывается только после разрешения. Затем повторно проверяются `target`, `context` и `exe_name` (совпадение с `pre`, иначе `AbortedStale { StaleSnapshot }`), размер фрагмента (`<= MAX_FRAGMENT_BYTES`) и повторное `perm.allows(intent)`.
- `Phase 2`: выбор чистой функции ядра (`force_decision` для `Intent::ForceConvert`, `smart::decide_manual` для `Intent::ManualSmart`, `smart::decide` для `Intent::AutomaticTrigger`).
- `apply_decision`: для `Replace` снова вызываются `inspect_before_read`, проверка фокуса/`can_replace_range`, `verify_still_current` и только затем `replace_range_verified`. Ошибка переключения раскладки после успешной замены возвращается отдельно в `layout_switch_error` и не запускает слепой откат текста.

### Жизненный цикл и очистка контекста
- Текстовый фрагмент живёт только **в оперативной памяти** на время обработки текущей операции. Максимум 32 KiB (`MAX_FRAGMENT_BYTES`).
- `EditReceipt` в `SessionController` — **максимум один последний**, только в памяти, никогда на диске. Перезаписывается следующей заменой.
- `SessionController::clear_context()` и `TextAdapter::clear_context()` вызываются (а сохранённый `EditReceipt` уничтожается) при:
  - смене активного окна, фокусного поля, поколения фокуса (`focus_generation`) или пользователя сеанса;
  - переходе в исключённое приложение или защищённое поле;
  - блокировке сеанса / переходе на secure desktop;
  - нажатии паузы автоматики или явной команде сброса;
  - отзыве разрешений ОС или завершении процесса.

## 4. Единицы смещений (критически важно)

В проекте одновременно существуют три системы координат. Их смешение — источник потери текста, поэтому границы типизированы и конвертируются только проверяемыми функциями:

| Система | Где используется | Тип | Проверки |
|---|---|---|---|
| **UTF-8 байты** | Внутри `intentshift-core`: `Range { start, end }`, индексы в `fragment` | `usize` байты, полуинтервал `[start, end)` | `start <= end <= text.len()` и `text.is_char_boundary(start/end)` (`Range::new`, `Range::slice`) |
| **UTF-16 code units** | Win32 (`EM_GETSEL`, `EM_SETSEL`, `WM_GETTEXT` буферы), `TextSnapshot::cursor_utf16`, `selection_utf16`, `EditReceipt::inserted_range_utf16` | `usize` кодовых единиц UTF-16 | Конвертация только через `utf8_to_utf16_index` / `utf16_to_utf8_index` / `Range::to_utf16` / `Range::from_utf16`; отказ при попадании смещения внутрь суррогатной пары (`utf16_to_utf8_index` возвращает `None`) |
| **Позиции клавиш / виртуальные коды** | Физическая карта раскладки (позиции рядов клавиатуры), Win32 `VK_*` / scancode | Отдельные таблицы позиций, не индексы строк | Для карты клавиш используются позиции слотов, а не байтовые индексы строк |

Проверки на границах:
- Emoji (например `🙂` — суррогатная пара в UTF-16, 4 байта в UTF-8), составные последовательности (`e` + U+0301), ZWJ-последовательности не «разрезаются» произвольными смещениями: `Range` создаётся только через `Range::new`/`Range::from_utf16`, а ядро выбирает границы только на разделителях токенов или явных границах выделения, которые сами проверены на `char` boundary.
- Нормализация Unicode (NFC/NFD/NFKC) **никогда не применяется к тексту, возвращаемому в приложение**: исходные байты вне изменяемого диапазона сохраняются дословно.

## 5. Контракт решения ядра (`crates/core`)

Ключевые типы определены в `crates/core/src/types.rs`:

- `Decision { action: Action, next_layout: NextLayout, confidence: f32, reason: ReasonCode }`
  - `Action::KeepUnchanged` — ничего не менять (`confidence` отражает уверенность модели в решении/оценке причины — интерпретация описана в [LANGUAGE_ENGINE.md](LANGUAGE_ENGINE.md));
  - `Action::Replace(Replacement { range, expected_original, replacement })` — заменить ровно `range` (UTF-8 байты во входном фрагменте), предварительно убедившись, что `text[range] == expected_original` и диапазон не пересекается с `detect_protected` (кроме явного `ForceConvert` на разрешённом поле).
- `next_layout: NextLayout` — `Keep` или `Switch(LayoutId)`; рекомендация для продолжения набора отделена от `Action`.
- `ReasonCode` — конечный набор стабильных машинных причин (`serde(rename_all = "snake_case")`): `SafetyContextBlocked`, `ProtectedFragment`, `ProtectedFragmentMixed`, `UnknownOrForeignScript`, `ManualForced`, `ManualSmartSelection`, `UnambiguousDictionary`, `StrongMorphology`, `NgramContextAgreement`, `NeighborContextSupport`, `ShortAmbiguousToken`, `LowMarginAbstain`, `LayoutMismatchEvidence`, `NoEvidenceAbstain`, `SuggestCandidateOnly`.
- `force_convert(text, direction)` — принудительное преобразование по карте клавиш (`Direction::UsToRu`, `Direction::RuToEn`) без языкового арбитража. Отделено от умного выбора явно и в коде, и в `Intent::ForceConvert`.
- `smart::decide(&SmartInput)` (при `Mode::Manual` для фонового триггера воздерживается), `smart::decide_online_prefix(prefix, layout, mode)` (только текст до каретки, без подглядывания в будущие слова), `smart::decide_manual(&ManualInput)` (явная ручная умная команда по `target_range` / `selection_utf16` / словам перед `cursor_utf16`).

### Политика логирования и диагностики решений
Типы `Decision`, `Replacement`, `TextSnapshot`, `EditReceipt` имеют вывод `Debug` для удобства разработки, **поэтому запрещено логировать их через `{:?}` в сетевые/файловые логи, телеметрию или CI-отчёты с реальным вводом**. В диагностике и CI-логах допускаются только: `action_kind()`, `next_layout`, `reason`, численная `confidence`, длина `range` в байтах/UTF-16 единицах, `TextVersion`, счётчики и агрегаты. Строки `expected_original`, `replacement`, `inserted_text`, `replaced_text` (и сам ввод пользователя) в логи не пишутся. В `intentshift-bench` и unit-тестах выводятся только заранее написанные для теста синтетические примеры — это тестовые строки, а не пользовательский ввод.

## 6. Платформенный контракт (`crates/platform`)

### `TextAdapter` (`crates/platform/src/lib.rs`)
Все платформенные реализации обязаны соблюдать единый контракт:

- `inspect_before_read(&self) -> Result<PreContextSnapshot, PlatformError>` — проверка окна, фокуса (`has_focus`), secure desktop / блокировки (`secure_desktop`, `session_locked`), категории приложения (`app_category` — вычисляется по широким классам; `exe_name` сохраняется только как basename и не даёт права читать/автоматизировать), типа/стиля поля (`field_kind`, включая `ES_PASSWORD` и неизвестный класс → `FieldKind::Unknown`), IME-составления (`ime_composing`). Возвращает `TargetIdentity { window_id, focus_generation }` и `FieldContext`.
- `read_verified(&mut self) -> Result<VerifiedState, PlatformError>` — повторная проверка контекста, чтение ограниченного фрагмента, каретки и выделения (UTF-16), текущей раскладки `LayoutId` целевого окна (если раскладка не RU/EN или неизвестна — `Err(PlatformError::UnsupportedCapability(...))` или осторожная обработка без переключения; ядро для неподдерживаемой раскладки выбирает бездействие).
- `verify_still_current(&self, expected, range, expected_original) -> Result<(), PlatformError>` — проверка: живое окно, то же окно и поколение фокуса, тот же `FieldContext`, фокус сохранён, та же раскладка, неизменное выделение/курсор, неизменный текст (сравнение версии и точного содержимого `expected_original` по диапазону в UTF-16 и/или UTF-8).
- `replace_range_verified(&mut self, expected, replacement) -> Result<EditReceipt, PlatformError>` — точечная замена диапазона без буфера обмена и без цепочек `Backspace`, с предварительной проверкой `verify_still_current` и последующей проверкой результата в поле.
- `switch_layout(&mut self, layout) -> Result<(), PlatformError>` и `current_layout(&self) -> Result<LayoutId, PlatformError>` — переключение и проверка фактической активной раскладки целевого окна/потока.
- `undo_receipt(&mut self, receipt) -> Result<(), PlatformError>` — отмена **только своего** `EditReceipt`, и только если диапазон вставленного текста всё ещё содержит ровно `receipt.inserted_text` и версия/окружение соответствуют предусловиям (пользователь с тех пор не редактировал этот диапазон и не сменил поле/окно). Реализация — выделение точного диапазона вставленного текста и нативная точечная замена его на `replaced_text` (например `EM_SETSEL` + `EM_REPLACESEL` с `wparam=TRUE`, чтобы сам контролл корректно вёл свой undo-журнал), а **не `Ctrl+Z` и не `Backspace`**.
- `clear_context(&mut self)` — стирание внутренних ссылок/кэшей и инвалидация старых снимков (увеличение `focus_generation`).

### Возможности (`Capabilities`)
Структура `Capabilities` сообщает, что адаптер реально умеет в данном контексте:
- `can_read_text` — можно ли читать разрешённый фрагмент этого поля;
- `can_replace_range` — можно ли точечно заменять диапазон без перезаписи всего поля;
- `can_switch_layout` — поддерживается ли переключение системной раскладки целевого окна/потока;
- `can_undo_own_edit` — можно ли безопасно отменить собственную последнюю замену по предусловиям.

Если возможность отсутствует (`false`), `SessionController` не пытается обходить её: замена при `can_replace_range == false` не выполняется (`AbortedStale { FocusLost }` или явная ошибка невозможности в реализации), при `can_switch_layout == false` возвращается `next_layout_applied = false` (и `layout_switch_error = Some(UnsupportedCapability("switch_layout"))` при `Replace`). Фиктивный успех запрещён.

## 7. Windows-адаптер: выбор способов редактирования

Цель M1+ — Windows 11 x64 с отдельной проверкой Windows 10 22H2 x64. Сравнение подходов:

| Способ | Где работает лучше всего | Чтение | Точечная замена диапазона | Ограничения и риски | Решение для IntentShift |
|---|---|---|---|---|---|
| **Штатные сообщения Win32 Edit/RichEdit** (`WM_GETTEXT`, `EM_GETSEL`, `EM_SETSEL`, `EM_REPLACESEL`) с `SendMessageTimeoutW` | Блокнот, классические `Edit`/`RichEdit` контроллы, многие нативные поля | Хорошее (`WM_GETTEXT`/`WM_GETTEXTLENGTH` и `EM_GETSEL` системно маршалятся ОС между процессами) | Точечная замена выделенного диапазона одним шагом, интегрируется с undo-очередью контролла (`wparam=TRUE`) | Не покрывает текст внутри web/Chromium/Electron без HWND; указательные сообщения вроде `EM_GETTEXTRANGE` безопасны только в своём процессе или с явным маршалингом — мы их **не используем кросс-процессно**; таймаут обязателен при зависшем целевом окне | **Основной проверяемый путь M0–M1** для стандартных `Edit`/`RichEdit`; только маршалящиеся стандартные сообщения с `SMTO_ABORTIFHUNG` + верификация после каждой операции |
| **UI Automation (`IUIAutomationTextPattern` / `TextRange`)** | Chrome, Edge, Firefox, Office, многие XAML/WinUI поля (при поддержке провайдером) | `DocumentRange().GetText(max)` — с ограничением длины; COM-вызовы оборачиваются контролем времени/отдельным исполнителем, чтобы не вешать основной поток | Точечный `TextRange` только если провайдер поддерживает редактирование; `ValuePattern.SetValue` перезаписывает ВСЁ значение целиком и как стандартный путь **запрещён** (ADR-0004) | Поведение сильно зависит от стороннего провайдера UIA; медленнее; возможен отзыв разрешений или частичный отказ провайдера | Вводится поэтапно (M1–M2) только после тестов на конкретных приложениях из [COMPATIBILITY.md](COMPATIBILITY.md) |
| **TSF (`ITfContext`, `ITfRange`, `ITfEditSession`)** | Редакторы с поддержкой TSF (Office, современные текстовые поля Windows) | Синхронные `RequestEditSession` через `ITfEditSession` | Модельная точность: `ITfRange::SetText` на точном диапазоне внутри синхронной сессии редактирования без перезаписи всего документа и без мерцания выделения | Высокая сложность COM/`unsafe` FFI: реализация `ITfEditSession` со счётчиками ссылок, STA-потоки, время жизни `ITfContext`, отсутствие паник через FFI | Вводится отдельным изолированным модулем после проверки Win32 пути, без регистрации системного TSF text service (см. ниже). Полузаконченный TSF в релиз не идёт |

Все вызовы сообщений в чужие окна ограничиваются `SendMessageTimeoutW` с флагом `SMTO_ABORTIFHUNG` и малым таймаутом (~100 мс), чтобы зависший редактор не повесил IntentShift.

### Portable поставка и регистрация в ОС
- Путь через Win32 сообщения (и клиентский COM UI Automation без регистрации сервера) **не требует** регистрации DLL/COM в реестре и прав администратора → возможна поставка portable `IntentShift.exe`.
- Полноценная регистрация собственного TSF Input Processor / Language Profile требовала бы регистрации COM-компонента в системе (права администратора). Для базовой функции переключения/исправления раскладки она не нужна и в portable-сценарии сознательно не используется.
- Переключение раскладки выполняется для потока целевого окна: `GetKeyboardLayout(thread_id)` (проверка фактической раскладки именно целевого потока, а не только потока самой утилиты), загрузка/активация `LoadKeyboardLayoutW` и уведомление целевого окна `WM_INPUTLANGCHANGEREQUEST` с последующим опросом `GetKeyboardLayout(thread_id)` в ограниченном цикле ожидания. Вызов `ActivateKeyboardLayout` из потока утилиты сам по себе меняет раскладку потока утилиты — на него одного полагаться нельзя.

## 8. macOS и Linux адаптеры (план M10/M11)

Единый `TextAdapter` отображается на ОС следующим образом, с честным сигналингом отсутствующих возможностей:

- **macOS (M10):** Accessibility API (`AXUIElement`, `AXValue`/`AXSelectedTextRange`, чтение через `AXString`) + исследование InputMethodKit. Перед чтением обязательны: проверка доверия Accessibility (`AXIsProcessTrusted`); проверка роли поля (`AXTextField`/`AXTextArea` — разрешено, `AXSecureTextField` — запрещено без чтения); проверка включённого защищённого ввода системы (`IsSecureEventInputEnabled` — при `true` немедленный отказ без чтения). Любой отзыв разрешения Accessibility → `PermissionDenied` и очистка контекста. Изменение текста — только через точечное выделение диапазона + `AXSelectedText` при подтверждённой поддержке и последующей проверке результата, никогда через перезапись всего `AXValue`.
- **Linux (M11):**
  - **X11:** отдельно проверяются окна, фокус, владение PRIMARY/CLIPBOARD выделениями (мы не используем буфер обмена как штатный транспорт — PRIMARY selection тоже не портится) и возможность локального ввода через XTEST только для согласованного диапазона с верификацией. Права и модель X11 слабее для приватности (клиенты одного display могут наблюдать ввод), что честно документируется в `THREAT_MODEL.md`.
  - **Wayland:** композиторы изолируют ввод между клиентами — универсального «глобального чтения и перезаписи любого окна» нет и не обещается. Рабочий путь — модули ввода **IBus / Fcitx5** (штатный контекст IM вокруг курсора `surrounding_text` и `commit` строки в подтверждённом диапазоне). Где `surrounding_text` не поддерживается приложением (терминалы, игры, защищённые поля) — `can_read_text = false` или ограниченные ручные операции. Композиторы **GNOME** и **KDE** проверяются раздельно. Планируемый **GTK4** относится к окну настроек/индикатора, а не к обещанию глобального доступа к каждому тексту.

## 9. Границы доверия

1. **Пользователь → Горячие клавиши/профили:** пользовательские настройки валидируются (разрешённые enum-значения, пороги в допустимом диапазоне); профиль приложения может только запретить или сузить поведение, но не снять защиту паролей/secure desktop или включить автоматику по одному имени процесса.
2. **Целевое приложение → Адаптер:** всё, что возвращает чужое окно (длина текста, указатели COM/UIA, класс окна, выделение, коды возврата, таймауты), считается недоверенным. Размеры ограничиваются (`MAX_FRAGMENT_BYTES`), указатели проверяются, состояние перепроверяется после каждой записи.
3. **Ядро → Адаптер:** адаптер не доверяет `Decision` слепо — сам проверяет диапазон (`Range::to_utf16` на реальном текущем тексте), `expected_original` (побайтово/по UTF-16 словам совпадение) и политику контекста до записи.
4. **Персональный профиль (M5) → Ядро:** файл профиля проверяется по схеме, версии схемы и целостности; повреждённый, чрезмерно большой или несовместимый файл отклоняется с безопасным возвратом к неизменяемой встроенной базе. Персональные правила не могут отключить защиту паролей и защищённых технических фрагментов.
5. **Сеть → Обновления (M7):** полностью изолированный отключаемый модуль, не получающий доступ к тексту, словарю или контексту редактирования. Без проверки доверенной подписи/хеша автоматическая установка запрещена (подробнее в [THREAT_MODEL.md](THREAT_MODEL.md) и [RELEASING.md](RELEASING.md)).
