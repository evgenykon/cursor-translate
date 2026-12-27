# Cursor Translate

Тулза для Windows (потом macOS): иконка в трее, глобальная горячая клавиша.
Выделяешь текст в любом приложении → жмёшь комбинацию → рядом с курсором
появляется попап с переводом. Фокус остаётся в приложении, ничего не нужно
копировать вручную и переключать окна.

```
выделил текст (в браузере / Word / PDF / IDE / чём угодно)
   → Ctrl+Alt+Space
   → захват выделенного: UI Automation → Ctrl+C (буфер сохраняется и возвращается)
   → перевод: OpenRouter, бесплатные модели (:free), стрим, 2–9 с
   → попап в 12–16 px от курсора: оригинал мелко серым, перевод крупно
   → закрывается по Esc / клику мимо / через 30 с
```

## Решения

| Решение | Выбор | Почему |
|---|---|---|
| Платформы | Windows сейчас, macOS потом | приоритет пользователя |
| Стек | Rust, один workspace на обе ОС (egui/winit для попапа) | как `family-tree-rust`; один бинарь, нет рантайма |
| Сборка macOS | только GitHub Actions (macos runner) | Mac-машины нет; паттерн из `my-books` |
| Триггер | глобальная клавиша по **уже выделенному** тексту, без «режима прицела» | выбрано пользователем; проще и предсказуемее |
| Перевод | **OpenRouter, бесплатные модели (`:free`)**, без оплаты | выбрано пользователем (28.12.2026); ключ OpenRouter уже есть |
| Ключ | `api_key` из `%APPDATA%\CursorTranslate\config.json`; при отсутствии — `OPENROUTER_API_KEY`, затем `%APPDATA%\OpenRouterTray\config.json` | отдельный ключ не обязателен, в репо ничего не хранится |
| Попап | тёмное облачко у иконки в трее (хвостик указывает на иконку): оригинал мелко серым + перевод крупно | выбрано пользователем |
| Настройки | `%APPDATA%\CursorTranslate\config.json` | секреты только локально (DPAPI как в `my-books`) |
| Длина текста | до **200 символов** (`max_chars`) | выбрано пользователем 28.12.2026: длинные куски не переводим, обрезаем с «…» |

## Проверено в сессии (28.12.2026, ключ из openrouter-tray)

**OpenRouter `POST /api/v1/chat/completions`** с `stream: true`, `temperature: 0`,
`reasoning: {"effort": "minimal", "exclude": true}`, `max_tokens: 800`.

- Бесплатных моделей (`:free`) в `/models` — 14. Список плавает, поэтому он в
  конфиге, а не в коде.
- **Работают и дают хороший перевод:**
  `nvidia/nemotron-3.5-super-vl:free` (TTFT 2.4–6.9 с, всего 2.5–7.1 с),
  `prime-intellect/intellect-4:free` (TTFT 0.5–1.5 с, но часто 429),
  `recursive/flint-v1.1:free` (TTFT 6–10 с, стабильно).
- **Отдают 429 upstream в тестах:** `google/gemma-4-31b-it:free`,
  `google/gemma-4-26b-a4b-it:free`, `z-ai/glm-5.3:free`, `~z-ai/glm-latest:free`,
  `liquid/lfm-3-1.7b:free`, `particle-ai/particle-1:free`. Отказ приходит за
  ~0.3 с и может пройти через минуту.
- **Не годятся:** `nvidia/nemotron-3.5-lightning:free` и `intellect-4` на длинном
  тексте без `reasoning.exclude` тратят весь `max_tokens` на reasoning и отдают
  пустой ответ → `reasoning: {effort: "minimal", exclude: true}` обязателен;
  `scaledown/toolcall:free` требует `tools`; `nvidia/nemotron-3-ultra-...` → 404.
- **Массив `models` в запросе — максимум 3 модели, и на upstream-429 OpenRouter
  НЕ перебирает следующие.** Ротацию делает клиент: идём по списку из конфига,
  на 429/5xx/404/timeout берём следующую модель, упавшую помечаем cooldown 60 с.
- С клиентской ротацией 5 успешных переводов из 5 (RU→EN и EN→RU): 1.9–8.7 с,
  стоимость `usage.cost = 0`, лимит ключа не расходуется (осталось $56.9 из $60
  недельных). Качество: «Быстрая коричневая лиса перепрыгивает через ленивую
  собаку», «Выделите любой текст в любом приложении, нажмите горячую клавишу, и
  всплывающее окно с переводом появится рядом с курсором».
- Для сравнения: Google free отдавал 0.1–0.9 с, но `client=gtx` получал 429 с
  этого IP. Оставлен как возможный быстрый фолбэк в «Открытых вопросах».

## M0 — сделано (28.12.2026)

Работает без GUI-попапа: трей → `Ctrl+Alt+Space` → захват (UIA → Ctrl+C) → перевод
OpenRouter → лог, подсказка и тост у иконки в трее.

- Крейты: `ct-core` (конфиг, язык, OpenRouter-клиент с ротацией и cooldown, лог),
  `ct-windows` (трей на `Shell_NotifyIconW`, `RegisterHotKey`, UIA, буфер),
  `ct-app` (бинарь `cursor-translate`).
- Проверки, которые прошли на этой машине:
  - `cargo test` — 8 unit-тестов (парсер хоткея, направление языка, обрезка до 200, кэш).
  - `cursor-translate --translate "…" --to ru` → `model: nvidia/nemotron-3.5-super-vl:free,
    ttft 3.88 s, total 5.12 s` + перевод.
  - `scripts/e2e-hotkey.ps1`: Chrome с выделенным абзацем, `Ctrl+Alt+Space` через
    `keybd_event` → лог: `нажата горячая клавиша` → `захват[uia] за 35 мс: …` →
    `перевод[nvidia/nemotron-3.5-super-vl:free] ttft 3.95s всего 4.86s: …`,
    буфер обмена не изменился (`clipboard_untouched=True`).
  - WinForms TextBox (UIA TextPattern недоступен) → `source: clipboard`, текст
    захвачен, буфер восстановлен.
  - Второй запуск экземпляра → `уже запущена другая копия — выхожу`.
  - 200 символов: текст из 10 предложений обрезан с «…» и переведён.

## Поток и модули


```
hotkey (RegisterHotKey)  ──►  capture  ──►  translate  ──►  popup
                              │               │                │
                       UIA TextPattern   OpenRouter :free   topmost, NOACTIVATE,
                       → Ctrl+C + буфер  + ротация + кэш     рядом с курсором
```

| Крейт | Ответственность |
|---|---|
| `ct-core` | конфиг, направление перевода (ru↔en по скрипту текста), клиент OpenRouter (SSE-стрим, ротация моделей, cooldown), LRU-кэш по (текст, язык), лимит длины |
| `ct-windows` | трей, `RegisterHotKey`, захват (UIA `TextPattern.GetSelection`, затем Ctrl+C с сохранением/возвратом буфера), попап (winit+egui, `WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, `WS_EX_TOPMOST`) |
| `ct-macos` | `NSStatusItem`, `global-hotkey`, Accessibility API (`AXSelectedText`), `NSPanel` non-activating, CGEvent для позиции курсора |
| `ct-app` | склейка, трей-меню, `--translate "текст" [--to ru]` для headless-проверки без GUI |

### Захват выделенного (Windows)

1. **UI Automation** (проверено на Chrome и WinForms-TextBox):
   - `GetFocusedElement()` → `GetCurrentPatternAs(UIA_TextPatternId)` → `GetSelection()`;
     работает в EDIT/RICHEDIT/Notepad/Word, где TextPattern есть у сфокусированного элемента.
   - Важно: в **Chromium/Electron** `GetFocusedElement()` возвращает Pane окна
     (`Chrome_WidgetWin_1`), а не документ, и TextPattern у него нет. Поэтому второй шаг:
     `ElementFromHandle(GetForegroundWindow())` → `FindFirst(Descendants, ControlType ==
     Document)` → `TextPattern.GetSelection()`. Это и даёт выделенный текст страницы.
   - Третий шаг — `FindFirst(Descendants, IsTextPatternAvailable == true)` для прочих
     приложений. Буфер не трогается, ~35 мс.
2. **Fallback — Ctrl+C**: сохранить текущий буфер (CF_UNICODETEXT), `SendInput`
   Ctrl+C в активное окно, подождать 50–150 мс по `GetClipboardSequenceNumber()`,
   прочитать буфер, вернуть старый. Сработал на WinForms TextBox (там UIA TextPattern
   недоступен). Не срабатывает в окнах от админа, если тулза не elevation.
3. **Нет текста** (игры, картинки, сканы) → в логе и тосте «Не удалось получить
   выделенный текст».

Позиция попапа: `GetCursorPos()` в момент нажатия клавиши; смещение (+14, +18);
если не влезает — разворот влево/вверх; ширина 320–460 px по длине текста.

### Перевод (OpenRouter)

- Эндпоинт: `https://openrouter.ai/api/v1/chat/completions`, тело:
  `{model, messages:[{role:"system",...},{role:"user",text}], stream:true,
  temperature:0, max_tokens:800, reasoning:{effort:"minimal", exclude:true}}`.
- Промпт: `You are a translation engine. Translate the user's text into <Russian|English>.
  Output only the translation, no explanations, no quotes.` Направление выбирает
  `ct-core`: есть кириллица → English, иначе → Russian (переопределяется `target_lang`).
- Модель: идём по `models` из конфига (по умолчанию
  `["nvidia/nemotron-3.5-super-vl:free", "prime-intellect/intellect-4:free",
  "recursive/flint-v1.1:free", "google/gemma-4-31b-it:free", "z-ai/glm-5.3:free"]`).
  HTTP 429/5xx/404/таймаут → следующая модель, упавшей ставим cooldown 60 с;
  весь список в cooldown → в попапе «Перевод недоступен, попробуйте через минуту».
- Стрим SSE: первый токен → сразу текст в попапе, курсор не блокируется;
  пока токенов нет — «Перевожу…». Кэш (LRU, 100 пар текст+язык) — повторный
  хоткей по тому же выделению отвечает мгновенно.
- Таймаут на модель 20 с, общий 45 с. Ошибки — в лог
  `%APPDATA%\CursorTranslate\logs\app.log`.

### Попап

- Окно: `WS_POPUP`, `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`,
  показ через `ShowWindow(SW_SHOWNOACTIVATE)` — фокус и ввод остаются в исходном
  приложении, набор текста не прерывается.
- Содержимое: тёмный фон, оригинал (мелко, серым, до 2 строк) + перевод (крупно, светлым,
  дописывается по мере стрима), пока идёт запрос — «Перевожу…».
- Закрытие: Esc, клик мышью вне попапа, повторное нажатие хоткея, 30 с.

### Трей и настройки

- Иконка в трее; меню: `Перевести выделенное (Ctrl+Alt+Space)`, `Язык перевода: auto`,
  `Запускать при входе`, `Выход`.
- `config.json`: `hotkey`, `target_lang` (`auto`), `models` (список `:free`),
  `reasoning_effort` (`minimal`), `max_tokens` (800), `cooldown_s` (60),
  `max_chars` (200), `timeout_ms`, `popup_width`, `api_key` (если нет — берётся
  из окружения/`openrouter-tray`).
- Однократный запуск (`Local\CursorTranslate` mutex), лог в
  `%APPDATA%\CursorTranslate\logs\app.log` (ротация).

## Вехи

**M0 — каркас захвата (Windows).** ✅ сделано (см. раздел выше). Бинарник: трей,
глобальный хоткей, захват выделенного (UIA → Ctrl+C), перевод через OpenRouter в
лог/трей-тост.

**M1 — попап у курсора.** Окно `NOACTIVATE`, позиция у курсора, оригинал+перевод
стримом, ротация моделей + cooldown, кэш, конфиг, автозапуск.
*Готово:* в Блокноте с выделенным текстом: нажал хоткей → попап появился рядом
с курсором, перевод дописывается на глазах, можно продолжать печатать в
Блокноте, Esc закрывает.

**M2 — надёжность.** Захват в PDF-читалке, Electron-приложении, терминале;
длинный текст (>200 символов, `max_chars`) — обрезка с пометкой (уже есть);
настройка хоткея; лог без падений; проверка на 5+ приложениях.

**M3 — упаковка и релиз (Windows).** Портативный zip + автозапуск, CI-релиз по
тегу `vX.Y.Z` (exe + zip), проверка установки на чистом профиле.

**M4 — macOS.** `NSStatusItem` + `global-hotkey`, Accessibility API для
выделенного текста, `NSPanel` без активации; сборка в GitHub Actions (macos
runner), dmg/zip в релизе.

**M5 (после M4, по запросу)** — OCR-фолбэк (Windows.Media.Ocr / Vision) для
текста на картинках; история переводов; перевод буфера обмена.

## Где это сломается

1. **Бесплатные модели OpenRouter — плавающая доступность и задержка.** В тестах
   `gemma`/`glm`/`lfm`/`particle` отдавали 429 upstream, `nemotron-3.5-lightning`
   тратил весь `max_tokens` на reasoning. Латентность первого токена 0.5–7 с
   (обычно 2.5–4 с) — это не «мгновенно», как Google (0.1–0.9 с); лечится
   стримом (текст появляется по мере генерации), кэшем и ротацией из 5 моделей.
   Через день список рабочих моделей может смениться → он в конфиге и правится
   без пересборки; в README/трее — подсказка, как посмотреть `/models`.
2. **Окна от админа.** `SendInput` из обычного процесса не доставит Ctrl+C в
   elevated-окно, UIA тоже может быть недоступен (UIPI). Либо запускать тулзу от
   админа, либо явно писать в попапе «нет доступа к окну».
3. **Попап, не крадущий фокус.** winit/egui по умолчанию активирует окно при
   показе; без `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE` хоткей сработает, а
   попап отберёт фокус и «съест» следующий ввод. Проверять на живом Блокноте,
   а не на логировании.
4. **Ключ OpenRouter.** Если ключа нет ни в конфиге, ни в окружении, ни в
   `openrouter-tray` — тулза не падает, а показывает в попапе «Нет ключа
   OpenRouter» и пункт трея «Указать ключ…». Ключ не коммитится, в лог не пишется.
5. **macOS TCC.** Accessibility-разрешение привязано к подписи бинаря: ad-hoc
   сборка из CI после обновления потребует выдать доступ заново. Варианты:
   стабильная self-signed подпись или явная инструкция «выдай Accessibility
   заново после обновления».
6. **Ctrl+C как fallback.** Некоторые приложения (терминалы, игры, часть
   Electron) не копируют выделение по Ctrl+C или копируют с задержкой; буфер
   может быть занят другим приложением в момент чтения. Поэтому UIA — основной
   путь, Ctrl+C — только фолбэк, буфер всегда возвращается.

## Открытые вопросы

- Добавить ли Google free (0.1–0.9 с, без модели) как «быстрый режим»/фолбэк к
  бесплатным моделям OpenRouter, когда те в cooldown.
- Нужен ли OCR для текста на картинках/видео (M5) или достаточно выделяемого текста.
- Нужна ли история переводов и «закрепить попап».
- Подпись macOS-сборки: self-signed в CI или ручная сборка на машине пользователя.

## Разработка

- Локально (Windows): `cargo +stable-x86_64-pc-windows-gnu build` — MSVC-линковка
  на этой машине ломается из-за MSYS `link` в PATH; в CI `windows-latest`
  собирает MSVC.
- Headless-проверка без GUI: `cursor-translate --translate "Hello world" --to ru`
  печатает перевод, какая модель ответила и время до первого токена;
  `--capture [--clipboard]` — что захватилось в активном окне и каким путём.
- E2E-проверка трея и хоткея: `powershell -NoProfile -ExecutionPolicy Bypass
  -File scripts\e2e-hotkey.ps1` (нужен Chrome и интерактивный рабочий стол).
  Хоткей в тесте шлётся через `keybd_event`/`MapVirtualKey`, а не через
  `SendKeys` — `SendKeys` не срабатывает для `Ctrl+Alt+Space` в этой связке.
- Лог приложения: `%APPDATA%\CursorTranslate\logspp.log` (переопределяется
  переменной `CURSOR_TRANSLATE_HOME` — так тесты не трогают реальные настройки).
- Плановые заметки — в Obsidian (`Projects/IT/Cursor Translate/План.md`).
