# AgentDeck

Терминальная рабочая среда на Rust с OpenCode Zen, локальными моделями, проектами, историей и диктовкой Whisper.

## Установка на Windows

Запустите `AgentDeck-Setup.exe` для Windows x64. Установщик распаковывает AgentDeck, whisper.cpp и многоязычную модель `base`. После установки Whisper доступен без загрузки модели из сети. Портативный режим `/S /PORTABLE /D=<абсолютный путь>` включает те же файлы.

Откройте AgentDeck из меню «Пуск» или запустите `AgentDeck.exe "C:\путь\к\проекту"` в терминале. Git нужен для панели diff. Для встроенной терминальной панели можно отдельно установить [Codex CLI](https://github.com/openai/codex) как локальный исполнитель команд. Она использует системную песочницу Codex, которую проверяет `AgentDeck.exe --doctor`. При `updateRequired` запустите штатную настройку `AgentDeck.exe --setup-sandbox`.

## Локальные модели

1. Запустите [Ollama](https://ollama.com/) с загруженной моделью или [LM Studio](https://lmstudio.ai/) с включённым локальным сервером и загруженной моделью.
2. В AgentDeck нажмите **F11** и выберите **Ollama** или **LM Studio / local API**.
3. Выберите модель и отправьте сообщение. **F12** открывает список моделей. Команда **Refresh model catalog** в палитре **F1** обновляет его после установки модели.

Ollama по умолчанию доступен на `http://127.0.0.1:11434`, LM Studio на `http://127.0.0.1:1234`. Вариант **LM Studio / local API** работает и с другим локальным сервером, который поддерживает `/v1/models` и потоковый `/v1/chat/completions`. Адреса можно изменить в секции `[local]`, путь к настройкам показывает `agentdeck --paths`. AgentDeck подключается к указанному адресу на этом компьютере. Для полностью автономной работы используйте модели и серверы, которые сами выполняют вывод локально.

## OpenCode Zen

Установите [OpenCode 2.x](https://opencode.ai/docs/cli/) и убедитесь, что `opencode --version` работает из терминала. Если CLI установлен вне PATH, задайте абсолютный путь к нему ключом `opencode` в настройках AgentDeck.

Нажмите **F3**. AgentDeck временно отдаёт терминал штатному входу OpenCode Zen. OpenCode проводит авторизацию и управляет своими учётными данными. После успешного выхода из команды AgentDeck возвращается к выбору моделей Zen. Обычный выбор провайдера доступен через **F11**.

Модели OpenCode Zen и локальных серверов работают в журнале переписки. OpenCode получает введённый текст и может продолжать свою сессию. В этом режиме агентские правки проекта и вызовы инструментов отключены. Для перехода на другой провайдер создайте задачу через **F2**. История предыдущей сессии остаётся доступной в журнале.

## Диктовка

**F7** начинает запись с системного микрофона. Повторное нажатие или предел в 60 секунд останавливает запись. Whisper расшифровывает звук локально и добавляет текст в черновик. **Enter** отправляет черновик, **Ctrl+C** отменяет распознавание.

Если запускаете один EXE без установщика, можно установить Whisper отдельно через `scripts/Install-Whisper.ps1`. На Linux и macOS установите [whisper.cpp](https://github.com/ggml-org/whisper.cpp), скачайте [ggml-base.bin](https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-base.bin) и укажите пути в секции `[voice]`. Пример лежит в `config.example.toml`. Для русского можно выставить `language = "ru"`, по умолчанию язык определяется по записи.

```sh
agentdeck --transcribe speech.wav
```

## Горячие клавиши

| Клавиша | Действие |
|---|---|
| F1 | Палитра команд |
| F2 | Новая сессия |
| F3 | Войти в OpenCode Zen |
| F4 / F5 / F6 | Файлы, diff и терминал |
| F7 | Диктовка Whisper |
| F8 | Компактный режим |
| F10 | Системные метрики |
| F11 / F12 | Провайдер и модель |
| Tab / Shift+Tab | Переключить фокус между панелями |
| Alt+Enter | Новая строка черновика |
| Ctrl+C | Остановить запись, ответ или команду |
| Ctrl+Q | Выйти |

## Сборка из исходников

На Debian и Ubuntu установите `build-essential`, `libasound2-dev` и `pkg-config`. На macOS для сборки требуются Xcode Command Line Tools. На Windows используйте Rust MSVC и Visual Studio Build Tools с C++.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

Для релизной сборки используйте `pwsh -File ./scripts/Build-Release.ps1`. Скрипт убирает пути машины сборки из диагностических строк бинарника. Для сборки установщика Windows используйте NSIS и `scripts/Build-Installer.ps1`. Сборка берёт Whisper из каталога, сгенерированного скриптом `Install-Whisper.ps1`. GitHub Actions содержит матрицу для Windows x64, Linux x86_64 и ARM64, macOS Intel и Apple Silicon.

[Карта исходников](docs/architecture.md) · [Интеграции](docs/providers.md) · [Проверки](docs/validation.md)
