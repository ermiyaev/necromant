# Обратная связь и где рассказать о проекте

## GitHub

- **Discussions** включены: спасибо, вопросы, «как настроить роутер», фото
  работающего принтера.
- **Issues**: шаблоны «Ошибка» (устройство, версия, журнал) и «Идея»;
  в списке шаблонов — ссылка на Discussions.
- В README есть раздел «Обратная связь» на русском и английском.

Ссылки работают только после того, как репозиторий станет публичным.

## Reddit

Где отвечать:

1. [Old Canon printer compatibility tip for Windows 10, 11](https://www.reddit.com/r/canon/comments/ttc07e/old_canon_printer_compatibility_tip_for_windows/) — r/canon, ровно про LBP-810. Тема старая, комментарии могут быть закрыты.
2. [Companies delete drivers](https://www.reddit.com/r/printers/comments/1o9cxqz/dont_you_just_love_it_when_companies_delete/) — r/printers.
3. [Canon MF8050Cn, is it hopeless](https://www.reddit.com/r/printers/comments/1v58sqq/canon_mf8050cn_i_have_this_old_printer_in_my/) — другой принтер, та же аудитория.
4. r/vintagecomputing, r/retrobattlestations — любят оживлённую технику, но
   требуют истории и фото, а не ссылки.

Правила: отвечать в существующих темах, где человек уже застрял; ссылку не
первой строкой; раскрывать авторство; отдельный рекламный пост снесут.

### Текст A — ответ владельцу LBP-810

> Same printer here, and I remember how annoying it was: the last Canon driver
> is 32-bit, and nothing modern will touch it. I couldn't find a working
> solution either, so I wrote one — just for myself at first.
>
> It creates a normal Windows printer queue on top of "Print to PDF" and then
> speaks to the printer in its own CAPT 1 language over USB, so Word, Excel or
> a browser just print. No Canon driver involved. There is also an Android app
> on the same engine: through a PC in the same network, through the router's USB
> port, or straight over an OTG cable.
>
> To be clear: I'm not selling anything, there is no paid version, no ads, no
> account, no telemetry. I earn nothing from it — I just want the printer to be
> useful to someone else instead of going to recycling. Source and builds:
> github.com/ermiyaev/necromant. If something doesn't print, open an issue with
> the log and I'll try to fix it.

### Текст B — общая тема «вендоры удалили драйверы»

> For Canon's old CAPT 1 lasers (LBP-800/810/1120/1210/3200) this is fixable
> without Canon: the printer protocol is simple enough to implement yourself.
>
> I wrote an open-source Windows app that renders the page and speaks CAPT 1
> straight over USB, plus an Android app for the same printer. Not a business:
> no price, no paid tier, no ads, no accounts, nothing collected. I made it
> because I hit the same wall and wanted my own LBP-810 to keep working — and
> I'd rather other people with this printer find it than throw a working machine
> away. Source and releases: github.com/ermiyaev/necromant. Note it covers only
> that family; Hi-SCoA models like LBP2900 use a different page format.

### Короткая версия

> Had the same LBP-810 problem. Wrote a free open-source tool that prints to it
> over USB without the Canon driver (Windows + Android). No ads, no paid
> version, I make nothing from it — just don't want these printers binned.
> github.com/ermiyaev/necromant

## Русские профильные ресурсы

1. **[forum.a3print.ru](https://forum.a3print.ru/)** — форум по ремонту
   принтеров, есть темы Canon LBP-1120, LBP-3010. Ближе всего по духу: люди
   чинят технику, а не покупают новую.
2. **[forum.ixbt.com, раздел принтеров](https://forum.ixbt.com/?forum=22)** —
   тема «Установка драйверов под Windows 11 для принтера» и подобные; аудитория
   техническая, ссылки на открытый код принимают спокойно.
3. **[4pda, «Принтеры, сканеры, МФУ»](https://4pda.to/forum/index.php?showtopic=269934)** —
   там же будет наша тема приложения; отдельно дублировать не нужно.
4. **[forum.resetters.com](https://forum.resetters.com/)** — ремонт и СНПЧ,
   темы по LBP-1120.
5. **[radiokot.ru](https://radiokot.ru/forum/)** — есть ветки ремонта
   LBP-1120; аудитория паяльника и «оживить, а не выбросить».
6. **[cyberforum.ru, драйверы](https://www.cyberforum.ru/printer-drivers/)** —
   много вопросов «нет драйвера под Windows 11», но модерация строже к ссылкам.
7. **[startcopy.su](http://www.startcopy.su/forum/)** — конференция по
   копировальной технике, ближе к сервисникам.

### Текст для русских форумов

> Здравствуйте. У меня такой же LBP-810, и я упёрся в ту же стену: драйвер
> только 32-битный, современные системы его не принимают. Принтер при этом
> живой, поэтому я написал программу, которая печатает на него напрямую по
> протоколу CAPT 1, без драйвера Canon.
>
> Windows 10/11: создаётся обычный принтер, Word и браузер печатают как
> обычно. Есть версия для Android: по сети через компьютер, через USB-порт
> роутера или напрямую OTG-кабелем.
>
> Денег за это не беру, платной версии, рекламы и подписок нет — не хотел
> выбрасывать рабочую технику и решил поделиться. Исходники и сборки:
> github.com/ermiyaev/necromant. Если что-то не печатает — напишите, разберусь.

Короткий вариант для комментария:

> У меня LBP-810, драйверов под современные системы нет. Написал свободную
> программу, которая печатает на него напрямую, без драйвера Canon (Windows и
> Android). Денег не беру, рекламы нет — просто жалко выбрасывать рабочий
> принтер. github.com/ermiyaev/necromant

## Порядок действий

1. Открыть репозиторий публично (иначе все ссылки — 404).
2. Проверить, что в истории нет лишнего.
3. Reddit: 2–3 ответа в живых темах, где человек уже ищет решение.
4. Русские форумы: начать с a3print и ixbt, там аудитория ближе всего.
5. Не создавать отдельных рекламных тем; отвечать по делу и с раскрытием
   авторства.

## Опубликовано (17.12.2026)

- **4PDA, Android — Программы:** тема `Necromant` —
  https://4pda.to/forum/index.php?showtopic=1131847 (аккаунт `stmatrix`;
  APK 0.11.103 загружен на сервер 4PDA, 6 скриншотов, RuStore + GitHub).
  Шапка обновлена 24.12.2026: версия 0.11.104, APK id `36842872`,
  Windows-капсула 0.13.60 id `36842875`, старый APK 0.11.103 удалён.
- **Reddit, r/coolgithubprojects:** пост про репозиторий —
  https://www.reddit.com/r/coolgithubprojects/comments/1ymku7r/necromant_print_to_a_canon_lbp810_on_windows_and/
  (аккаунт `stMatrix`).

Заметки по Reddit: темы из списка выше сейчас не подходят для ссылки —
`r/printers/1o9cxqz` в архиве, `r/canon/ttc07e` про старые PIXMA и общий
совет с драйверами, `r/printers/1v58sqq` про MF8050Cn. В r/canon и r/printers
правила запрещают рекламу/саморекламу (в r/printers — «zero tolerance»).
Свежие темы про LBP-1120: `r/printers/1yjyxbm` и `r/canon/1rt2knr` — туда
можно отвечать только по делу, без ссылки, или не трогать.
