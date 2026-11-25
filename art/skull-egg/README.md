# Пылающий череп — пасхалка «Некроманта»

Зацикленная анимация на прозрачном фоне: тлеющий череп в огне, 4 секунды,
бесшовный цикл. Заменяет картинку принтера на главном экране, когда срабатывает
условие пасхалки.

## Что откуда

```
art/skull-egg/
  README.md  этот файл
  src/       scene.html (сцена на WebGL), render.mjs (захват кадров),
             build.py (кодирование), matte.py (вырезание фона через ComfyUI),
             skull.png (спрайт черепа с альфой)
  out/       готовые файлы для вставки в приложения
```

Сцена целиком процедурная: череп — сгенерированный спрайт с альфой, огонь,
искры и пульсация глаз считаются шейдером. Поэтому фон честно прозрачный, без
зелёных краёв и без «вырезания» из видео.

Кадры в репозитории не лежат (240 PNG, 60 МБ) — они пересобираются за пару минут:

```powershell
cd art/skull-egg
npm i playwright-core        # один раз, использует установленный Chrome
cd src
node render.mjs --frames 240 --size 512 --out ..\frames
D:\AI\ComfyUI\.venv\Scripts\python.exe build.py
```

`render.mjs` берёт Chrome из `C:\Program Files\Google\Chrome\Application\chrome.exe`
(или из `CHROME_PATH`), рендер идёт в headless-режиме с прозрачным фоном.

## Файлы в `out/`

| Файл | Для чего |
|---|---|
| `necromant-skull-sheet-256px-30fps.png` (+ `.json`) | **основной для egui и Android**: один спрайт-лист 15×8 по 256 px, 120 кадров, 4 с |
| `necromant-skull-sheet-192px-24fps.png` (+ `.json`) | облегчённый лист 12×8 по 192 px, если экономить память |
| `necromant-skull-512-60fps.webm` | видео VP9 с альфа-каналом, 60 fps — превью, сайт, монтаж |
| `necromant-skull-512-30fps.webp` | анимированный WebP с альфой — Android `AnimatedImageDrawable` (API 28+) |
| `necromant-skull-256-25fps.webp` | то же в 256 px, лёгкий вариант |
| `necromant-skull-256-25fps.gif` | GIF, 1-битная прозрачность, только для быстрых превью |
| `necromant-skull-preview.html` | живое превью: анимация, шахматный фон, пауза |
| `necromant-skull-poster.png` | статичный кадр (иконка, «до» и «после») |

Превью открывается двойным кликом: череп вшит в страницу, файлы рядом не нужны.

## Почему спрайт-лист, а не GIF/видео

- **egui** показывает картинку текстурой и uv-подпрямоугольником: 120 кадров —
  это одна текстура 3840×2048 (31 МБ в памяти GPU), а не 120 текстур по 256 КБ.
  GIF/APNG пришлось бы декодировать в кадры вручную — тот же объём плюс код.
- **Android** умеет animated WebP нативно (`AnimatedImageDrawable`), без AndroidX
  и без Glide. Если нужен полный контроль над кадром — тот же лист в `Bitmap`.

## Вставка в egui

1. Положить лист в `app/assets/necromant-skull.png` и объявить рядом с остальными
   ресурсами в `app/src/bundle.rs`:

```rust
pub static SKULL_SHEET_PNG: &[u8] = include_bytes!("../assets/necromant-skull.png");
```

2. Загрузить один раз (как `load_glow`):

```rust
const SHEET_COLS: usize = 15;
const SHEET_ROWS: usize = 8;
const SHEET_FPS: f32 = 30.0;
const SHEET_FRAMES: usize = SHEET_COLS * SHEET_ROWS;

fn load_skull_sheet(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bundle::SKULL_SHEET_PNG).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let pixels = img.pixels().map(|p| {
        egui::Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3])
    }).collect();
    Some(ctx.load_texture("skull-sheet", egui::ColorImage { size, pixels },
                          egui::TextureOptions::LINEAR))
}
```

3. Рисовать кадр вместо картинки принтера (в `printer_hero` заменить `p.image`):

```rust
let frame = ((t * SHEET_FPS) as usize) % SHEET_FRAMES;   // t — секунды
let (cx, cy) = (frame % SHEET_COLS, frame / SHEET_COLS);
let du = 1.0 / SHEET_COLS as f32;
let dv = 1.0 / SHEET_ROWS as f32;
let uv = egui::Rect::from_min_max(
    egui::pos2(cx as f32 * du, cy as f32 * dv),
    egui::pos2((cx + 1) as f32 * du, (cy + 1) as f32 * dv),
);
p.image(tex.id(), img, uv, Color32::WHITE);
```

`t` — то же время, что крутит `draw_eye` (`ui.input(|i| i.time)`), так что анимация
живёт вместе с остальным интерфейсом. Прозрачность работает как у `printer.png`:
фон окна сквозь кадр виден, ореол `load_glow` остаётся под черепом.

Размер по умолчанию тот же (`w.clamp(96.0, 300.0)`), кадры квадратные — соотношение
сторон считается из текстуры, поэтому `printer_hero` менять почти не нужно.

### Вариант Б: тот же шейдер прямо в egui (0 МБ, 60 fps)

Капсула собрана на `eframe` с бэкендом `glow`, значит в неё можно отдать саму
сцену, а не кадры: шейдер из `src/scene.html` — обычный GLSL, `uT` крутится от
`ui.input(|i| i.time)`.

1. В шейдере заменить первую строку `#version 300 es` на `#version 330 core`
   (остальное совместимо: `in/out`, `texture()`).
2. Текстура черепа — `skull.png` (лежит рядом с README, 1024²), грузится как
   обычная `egui::TextureHandle` и передаётся в `glow` через `egui_glow::painter()`.
3. Рисовать `egui::PaintCallback` с `egui_glow::CallbackFn` в том же месте, где
   сейчас `p.image(...)`.

Плюсы: анимация не привязана к 4 секундам (живёт бесконечно, огонь не «моргает»
на стыке), размер кадра любой, в exe не добавляется ни мегабайта.
Минусы: нужен свой GL-стейт (VAO, буферы, `glEnable(GL_BLEND)` с
`premultiplied`), это ~60 строк кода в `main.rs`. Спрайт-лист проще и работает
на любой машине, даже если пользователь запускает сборку с `wgpu`.

## Вставка в Android

1. `necromant-skull-512-30fps.webp` → `android/app/src/main/res/raw/necromant_skull.webp`.
2. Показ (API 28+):

```kotlin
val drawable = ImageDecoder.decodeDrawable(
    ImageDecoder.createSource(resources, R.raw.necromant_skull)
) as AnimatedImageDrawable
drawable.repeatCount = AnimatedImageDrawable.REPEAT_INFINITE
imageView.setImageDrawable(drawable)
drawable.start()
```

Если минимальная версия ниже 28 — рисовать лист в `ImageView`/`Canvas` с
`postInvalidateDelayed(1000 / 30)` и `srcRect` по сетке из json.

## Палитра и характер

- Фон прозрачный, свечение огня отдаётся в альфу — можно ставить на любой тёмный
  фон, но задумано под фон окна (`#14161a` и около).
- Огонь тёплый (оранжевый → белый в ядре), череп холодный синевато-стальной:
  контраст держит силуэт на тёмной теме.
- Пульсация в глазницах — 2, 3 и 5 колебаний за цикл, без резких вспышек:
  «дышит», а не мигает.
- Цикл ровно 4 с: шум огня прокручивается на целое число периодов тайлинга
  (в `fbm` у координаты `y` замкнутый период), искры поднимаются целое число раз
  за цикл — поэтому последний кадр переходит в первый без шва. Проверка не на
  глаз: `t=0` и `t=1` считаются в один и тот же кадр (разница 0.0), а шаг
  `239 → 0` в кадрах не больше обычного соседнего (2.4 против 2.6).

## Что можно поправить одной правкой в шейдере

| Хочу | Где в `src/scene.html` |
|---|---|
| Огонь выше/ниже | `fire(p, uT, 3.0, 0.10, 0.62, 1.0)` — последние числа это высота |
| Череп крупнее/ниже | `RECT` в конце файла (`y: -0.07` опускает череп в огонь) |
| Глаза ярче/спокойнее | множитель `2.4` у `glow` и `pulse` рядом |
| Больше искр | цикл `for (int j = 0; j < 9; j++)` в `embers` |
