# ADR-0004: Win32 `Edit` → UIA → TSF без `ValuePattern.SetValue` и без TSF-регистрации

## Контекст

M0 поддерживает стандартные элементы `Edit`/`RichEdit20W`/`RICHEDIT50W` в приложениях Windows. TSF (`ITfEditSession`) и системная регистрация пока откладываются.

## Решение

- Чтение: `WM_GETTEXT`/`EM_GETSEL` с ограничением размера и политикой предварительной проверки (`inspect_before_read`).
- Запись: стандартные сообщения `Edit` через `SendMessageTimeoutW` с `SMTO_ABORTIFHUNG` (100–200 мс), `EM_REPLACESEL` с `wparam=TRUE` для точечной замены.
- Переключение раскладки: `LoadKeyboardLayoutW` + `WM_INPUTLANGCHANGEREQUEST`, проверка `GetKeyboardLayout(thread_id)` до 500 мс.
- Запрещено: `ValuePattern.SetValue`, буфер обмена, серии `Backspace`, слепой `Ctrl+Z`, `WM_UNDO`, TSF `ITfEditSession`, системная TSF-регистрация.
- Путь UIA/TSF — только позже как проверенный модуль без системной регистрации.

## Последствия

- Плюс: надёжная работа со standard `Edit` без зависимостей от UI Automation фреймворка и TSF.
- Минус: не поддерживаются сложные элементы без `Edit`-интерфейса до реализации UIA/TSF модуля.
- Ссылки: `platforms/windows/src/adapter.rs`.
