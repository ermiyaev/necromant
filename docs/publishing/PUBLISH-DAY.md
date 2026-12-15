# День публикации — чек-лист (0.11.103)

Всё готово, ждём команды. Порядок действий.

## Что уже сделано

- GitHub-релиз **v0.14.3** опубликован: стабильные имена `Necromant.apk`
  (0.11.103, versionCode 154), `Necromant-capsule.exe` (0.13.58),
  `Necromant-portable.zip` обновлены. README-ссылки на `releases/latest/download/...`
  оживут сразу после открытия репозитория.
- APK: `ru.necromant.print`, 0.11.103, versionCode 154, minSdk 21, 4 ABI,
  подпись CN=Necromant (`e12cfc6f...34` — SHA-256 файла).
- Финальная карточка: `art/publishing/video/endcard-final.png` (пустые полосы
  под GitHub / RuStore / APKPure).
- Ассеты APKPure: `art/publishing/en/` — `icon-512.png`,
  `feature-phone-1024x500-en.jpg`, `store-{main,settings,queue,scan}.jpg`
  (1080×1920, английские, сняты с 0.11.103 на API 34).

## 1. RuStore (консоль: app 2063800605)

1. Открыть `https://console.rustore.ru/apps/2063800605/versions`.
2. Нажать **«Опубликовать»** у одобренной версии 0.11.100 — она сразу выходит
   в каталог, ссылка `https://www.rustore.ru/catalog/app/ru.necromant.print`
   оживает (проверить через несколько минут).
3. Загрузить **новую версию**: файл `dist/Necromant-0.11.103.apk`, версия
   0.11.103, versionCode 154.
4. «Что нового» (RU):
   > Один APK на двух языках: язык берётся из системы, в настройках появился
   > ручной выбор «Язык» (Как в системе / Русский / English). Английский
   > интерфейс доведён до конца. Исправлен коллаж: полноэкранный просмотр
   > больше не перекрывает строку печати, а коллаж уходит в очередь одним листом.
5. Отправить на модерацию (до 7 дней; пока висит 0.11.100).

## 2. APKPure (консоль: developer.apkpure.com/console/ru.necromant.print)

Сейчас там висит черновик с русской 0.11.100 (EN-карточка уже заполнена).
Вариант А — чисто:

1. Скопировать из черновика в текстовый файл английское описание и короткое
   описание (если они отличаются от `docs/publishing/STORE.md`).
2. Удалить приложение в консоли.
3. Создать заново с тем же пакетом `ru.necromant.print`, загрузить
   `dist/Necromant-0.11.103.apk`.
4. Заполнить EN-текстами из `docs/publishing/STORE.md`, иконкой и графикой:
   - иконка: `art/publishing/en/icon-512.png` (512×512)
   - feature: `art/publishing/en/feature-phone-1024x500-en.jpg` (1024×500)
   - скриншоты: `art/publishing/en/store-main.jpg`, `store-settings.jpg`,
     `store-queue.jpg`, `store-scan.jpg` (1080×1920)
5. «What's new» (EN):
   > One APK, two languages: the app follows the system language, and Settings
   > has a Language switch (System / Русский / English). English UI is complete
   > across the app. Fixed collage: full-screen preview no longer hides the
   > print row, and the collage is queued as a single sheet.
6. Опубликовать и дождаться проверки (1–3 дня).

Вариант Б (если APKPure не даст создать заново или жалко терять проверку):
опубликовать черновик 0.11.100, дождаться выхода, затем обновить до 0.11.103
тем же «What's new».

## 3. После появления ссылок

1. Вписать в `art/publishing/video/endcard-final.png` строки под плашками:
   - `github.com/ermiyaev/necromant`
   - `rustore.ru/catalog/app/ru.necromant.print`
   - адрес страницы APKPure (из адресной строки/шаринга магазина)
2. Отправить готовую картинку в Telegram (`phone.py`).
3. Открыть репозиторий `ermiyaev/necromant` публично (перед этим — проверить,
   что в нём нет 4PDA/личных данных и секретов), затем посты по
   `docs/publishing/feedback.md`.
