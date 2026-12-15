<p align="center"><img src="assets/hero.svg" alt="NIVO Codex Account Switcher" width="100%"></p>
<p align="center"><a href="../README.md">English</a> · <b>Русский</b> · <a href="README.it.md">Italiano</a> · <a href="README.zh-CN.md">简体中文</a></p>

# Все аккаунты Codex под рукой

NIVO — переключатель аккаунтов Codex для Windows на Rust. Показывает остаток лимитов и время сброса, сохраняет профили и переключает вход для CLI и Codex Desktop. Интерфейс вдохновлён Material You: палитры Ирис, Мята и Роза, светлая, тёмная и системная темы.

<picture><source media="(prefers-color-scheme: dark)" srcset="assets/accounts-dark.png"><img src="assets/accounts-light.png" alt="Демонстрационные аккаунты NIVO" width="100%"></picture>

Все аккаунты на скриншотах вымышленные.

## Запуск

1. Установите Codex CLI и войдите в аккаунт.
2. Скачайте `Nivo-Windows-x64.zip` из [релизов](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/releases/latest), распакуйте и запустите `Nivo.exe`.
3. Импортируйте текущий вход или нажмите **Добавить аккаунт** для входа через браузер.
4. Нажмите **Переключить** у нужного профиля и подтвердите действие.

Если CLI не найден, задайте `NIVO_CODEX` — полный путь к `codex.exe`.

> [!IMPORTANT]
> Переключение закрывает Codex Desktop и запускает его снова, если он работал. Сохраните работу перед переключением. Уже запущенные CLI сохраняют прежний вход.

## Что внутри

- Недельный и пятичасовой лимиты, время сброса и процент в трее.
- Четыре языка: русский, английский, итальянский и китайский.
- Заметки к профилям, изменение порядка и подтверждение переключения.
- Возврат предыдущего входа при неудачном переключении.
- Автозапуск, трей и уменьшение анимации.

`Ctrl+1` — аккаунты, `Ctrl+2` — настройки, `Escape` — закрыть диалог. Для просмотра без входа: `Nivo.exe --demo`.

## Данные и сборка

В репозитории нет готовых аккаунтов, токенов, сессий и личных настроек. NIVO хранит профили локально; их содержимое включает данные входа и не шифруется приложением. [Хранение данных](PRIVACY.md), [полное руководство](REFERENCE.md), [участие и переводы](../CONTRIBUTING.md).

Для сборки нужны Windows x64, PowerShell 7, Rust stable GNU с rustfmt и MinGW-w64 (`gcc`, `windres` в `PATH`).

```powershell
git clone https://github.com/jgchkcu-maker/nivo-codex-account-switcher.git
cd nivo-codex-account-switcher
./build.ps1
```

Независимый проект, не связан с OpenAI или Google. Лицензия [MIT](../LICENSE).
