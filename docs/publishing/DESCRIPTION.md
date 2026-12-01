# Описание проекта для публикации

Черновик. Русский текст — основной, английский ниже. Это не текст карточки
магазина (он в `STORE.md`), а «большое» описание: для README, сайта и первой
публикации.

---

## Русский

### Принтер живой. Умерла программа

Canon LBP-810 — офисный лазерный принтер, который в своё время стоял почти в
каждом кабинете. Ему больше пятнадцати лет, он печатает 600 dpi, тянет А4,
греет барабан за полминуты и выдаёт страницу за страницей. Механически он
исправен — и это главное. Сломалась не железка, а её программная часть:
драйвер 2007 года написан как 32-битный GDI-модуль для ядра Windows XP и
работает через CAPT 1 — язык, который понимает прошивка принтера, но не
понимает современный спулер Windows 10 и 11. Драйвера для 64-битной системы
нет и уже не будет.

Отсюда два привычных решения, оба неудобные:

- держать рядом старый компьютер или виртуальную машину с Windows XP только
  ради печати одной страницы;
- собирать принт-сервер на одноплатном компьютере: Linux, CUPS, USB-кабель,
  отдельная коробка, которая живёт своей жизнью и падает отдельно от всего.

### Что сделано вместо этого

«Некромант» — полностью программное решение. Ни виртуальной машины, ни
отдельного устройства: принтер подключается к роутеру или к компьютеру, а
печать организует обычная программа.

**Windows.** Капсула создаёт принтер «Некромант» на стандартном драйвере
`Microsoft Print To PDF`, у которого вместо порта — файл. Word, Excel, Chrome и
любой просмотрщик печатают в него как в обычный принтер; Windows сама верстает
страницу и кладёт готовый PDF в файл. Капсула забирает файл, рисует страницы в
600 dpi и отправляет их в принтер своим кодом по протоколу CAPT 1 — тому
самому, который понимает прошивка. Документ `.docx`, брошенный в окно,
верстает сам Word, поэтому таблицы, картинки и поля остаются на месте.

**Android.** Приложение находит принтер в локальной сети и печатает прямо в
него — без компьютера. Там же сканер документов: камера, живой контур листа,
обрезка с перспективой, четыре фильтра и калибровка контраста под конкретный
принтер и тонер.

**Связка.** Телефон может печатать и через компьютер: тогда страницу
обрабатывает капсула, а телефон только отправляет PDF по локальной сети.

### Что это даёт

- принтер снова печатает из любых программ, без старых драйверов;
- не нужна вторая машина и не нужен отдельный принт-сервер;
- печать с телефона и сканирование документов — в том же приложении;
- всё работает в локальной сети, без облака и без отправки документов наружу.

### Совместимые модели

Проект вырос из LBP-810, но протокол у семейства общий. Ниже — модели, которые
программа узнаёт по USB-идентификаторам.

| Модель | Протокол | Проверено на устройстве |
|---|---|---|
| Canon LBP-810 | CAPT 1, SCoA | **да**, эта модель и разрабатывалась |
| Canon LBP-800 | CAPT 1, SCoA | нет |
| Canon LBP-1120 | CAPT 1, SCoA | нет |
| Canon LBP-1210 | CAPT 1, SCoA | нет |
| Canon LBP-3200 | CAPT 1, SCoA | нет |
| Canon LBP-2900 | CAPT, Hi-SCoA | нет, протокол ещё не реализован |
| Canon LBP-3000 | CAPT, Hi-SCoA | нет, протокол ещё не реализован |

Честная формулировка для описаний: **проект проверен на Canon LBP-810; остальные
модели семейства распознаются, но на реальных устройствах не тестировались.**
Модели с Hi-SCoA пока не поддерживаются вовсе.

### Чего проект не делает

- не устанавливает и не распространяет драйверы Canon — внутри программы нет
  ни одного файла Canon;
- не отправляет документы в интернет;
- не обещает поддержку всех принтеров Canon: только семейство CAPT, и из него —
  то, что проверено или хотя бы распознано.

---

## English

### The printer is alive. Its software is not

The Canon LBP-810 is an office laser printer that once stood in almost every
office. It is over fifteen years old; it prints 600 dpi, feeds A4, warms up in
half a minute and keeps going page after page. The hardware is fine. What died
is the software: the 2007 driver is a 32-bit GDI/CAPT 1 module written for the
Windows XP kernel, and the 64-bit spooler of Windows 10/11 cannot load it. No
driver is coming.

The usual workarounds are unpleasant: keep an old PC or a Windows XP virtual
machine just to print one page, or build a print server on a single-board
computer with Linux, CUPS and a USB cable — a separate box that fails on its own.

### What this project does instead

Necromant is pure software. No virtual machine, no extra device: the printer is
connected to a router or a computer, and an ordinary program handles printing.

**Windows.** The capsule creates a "Necromant" queue on top of
`Microsoft Print To PDF` with a file port. Word, Excel, Chrome or any PDF viewer
print to it as to a normal printer; Windows lays the page out and drops a finished
PDF into the file. The capsule picks it up, renders the pages at 600 dpi and sends
them to the printer over CAPT 1 — the protocol the 2007 firmware actually speaks.
A `.docx` dropped into the window is laid out by Word itself, so tables, images
and margins survive.

**Android.** The app finds the printer on the local network and prints to it
directly, with no computer. It also contains a document scanner: live sheet
outline, perspective crop, four filters and a contrast calibration for the
particular printer and toner.

**Together.** The phone can print through the computer as well: the capsule
processes the page and the phone only sends the PDF over the local network.

### Compatibility

| Model | Protocol | Verified on hardware |
|---|---|---|
| Canon LBP-810 | CAPT 1, SCoA | **yes** — the model this was built on |
| Canon LBP-800 | CAPT 1, SCoA | no |
| Canon LBP-1120 | CAPT 1, SCoA | no |
| Canon LBP-1210 | CAPT 1, SCoA | no |
| Canon LBP-3200 | CAPT 1, SCoA | no |
| Canon LBP-2900 | CAPT, Hi-SCoA | no, protocol not implemented |
| Canon LBP-3000 | CAPT, Hi-SCoA | no, protocol not implemented |

Honest wording for store pages: **tested on the Canon LBP-810; other models of the
family are recognised but have not been tested on real hardware.**

### What it does not do

- it does not install or ship Canon drivers — no Canon file is inside;
- it does not send documents anywhere outside the local network;
- it does not claim support for every Canon printer, only the CAPT family.

---

**Лицензия.** PolyForm Noncommercial 1.0.0: бесплатно для личного и
некоммерческого использования, коммерческое — с разрешения автора.
