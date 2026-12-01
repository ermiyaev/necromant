# Тексты карточек магазинов

Готовые формулировки под ограничения площадок. Короткое описание — до 80
символов, полное — до 4000. Правки только по фактам, без маркетинговых обещаний.

## Название

- RU: **Некромант — печать на Canon LBP**
- EN: **Necromant — Canon LBP printing**

## Короткое описание (≤ 80)

- RU: `Печать на Canon LBP-810 без мёртвого драйвера: Windows и Android`
- EN: `Print to a Canon LBP-810 without its dead driver: Windows and Android`

## Полное описание — RuStore / NashStore (RU)

```
Canon LBP-810 печатает до сих пор, но его драйвер 2007 года не работает в
64-битной Windows 10 и 11. «Некромант» возвращает принтер к работе без
виртуальной машины и без отдельного принт-сервера.

Windows. Программа создаёт обычный принтер «Некромант»: Word, Excel, Chrome и
любой просмотрщик печатают в него как в обычный принтер, а капсула сама
отправляет готовые страницы в LBP-810 по протоколу, который понимает его
прошивка. Документ Word, брошенный в окно, верстается самим Word, поэтому
таблицы и картинки остаются на месте.

Android. Приложение печатает прямо на принтер в локальной сети — без
компьютера. Внутри же сканер документов: камера, живой контур листа, обрезка с
перспективой, фильтры и калибровка контраста под ваш принтер и тонер.

Что важно знать:
• проверено на Canon LBP-810; другие модели семейства (LBP-800, 1120, 1210,
  3200) программа узнаёт, но на реальных устройствах они не тестировались;
• LBP-2900 и LBP-3000 пока не поддерживаются — у них другой протокол;
• всё работает в локальной сети, документы никуда не отправляются;
• драйверы Canon не устанавливаются и не распространяются.
```

## Full description — GitHub / F-Droid / AppGallery (EN)

```
The Canon LBP-810 still prints, but its 2007 driver cannot load in 64-bit
Windows 10/11. Necromant brings the printer back without a virtual machine and
without a separate print server.

Windows. The app creates an ordinary "Necromant" printer: Word, Excel, Chrome or
any PDF viewer print to it as usual, and the capsule sends the finished pages to
the LBP-810 over the protocol its firmware understands. A .docx dropped into the
window is laid out by Word itself, so tables and images survive.

Android. The app prints straight to the printer on the local network, with no
computer, and includes a document scanner: live sheet outline, perspective crop,
filters and a contrast calibration for your printer and toner.

Please note:
- tested on the Canon LBP-810; other models of the family (LBP-800, 1120, 1210,
  3200) are recognised but have not been tested on real hardware;
- LBP-2900 and LBP-3000 are not supported yet: they speak a different protocol;
- everything runs on the local network; documents are not uploaded anywhere;
- no Canon drivers are installed or redistributed.
```

## Что нового (шаблон)

- RU: `Исправлена ориентация страницы при печати PDF; тестовая страница контраста теперь одна на телефон и компьютер.`
- EN: `Fixed page orientation for PDF printing; the contrast test page is now the same on phone and computer.`

## Ключевые слова

`Canon LBP-810, LBP-800, LBP-1120, CAPT, драйвер, Windows 11, печать, сканер,
IPP, ретро-принтер, print server`

## Чего в текстах быть не должно

- «поддерживает все принтеры Canon» — неправда;
- «заменяет драйвер» — мы не драйвер, а отдельная программа;
- «работает на любой Windows» — только 10/11 x64;
- «бесплатно навсегда» и подобные обещания.

---

**Лицензия.** PolyForm Noncommercial 1.0.0: бесплатно для личного и
некоммерческого использования, коммерческое — с разрешения автора.
