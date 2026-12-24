# lepka3d

**3D-движок, с которым разговаривают.** Говоришь словами, что слепить, агент пишет короткий файл, а движок сразу показывает живую сцену. Дальше меняешь её словами или мышкой.

*[In English below](#in-english)*

![Видеокарта: вентиляторы вместо глаз, коса из кабеля питания](docs/img/gpu.png)

Геометрия, рендер и язык сцен написаны здесь с нуля, на Rust. Внутри нет Блендера, Open CASCADE или другого готового ядра.

## Чем он не похож на другие

- **Тело это глина, а не сетка.** Персонаж считается заново в каждом кадре, поэтому суставы не рвутся и не мнутся. Не нужны развёртка, кости с весами и ретопология.
- **Двигаешь ладонь, локоть сгибается сам.** Руки и ноги заданы двумя точками, а сустав движок находит сам.
- **Любое число может зависеть от времени.** Движение живёт в том же файле, что и форма.
- **Файл и окно это одно и то же.** Потянул глаз мышкой, и в тексте поменялось именно это число. Формулы и комментарии остаются.
- **Движок рассказывает агенту, что не так.** «Глаз не видно: он целиком внутри головы, строка 12». Агент чинит сам, не дожидаясь тебя.

| | |
|---|---|
| ![Оперативка](docs/img/ram.png) | ![Жёсткий диск](docs/img/hdd.png) |
| Оперативка жонглирует нулями и единицами | Жёсткий диск шагает: ступни ведут, колени сгибаются сами |
| ![Робот-бариста](docs/img/barista.png) | ![Пельмень](docs/img/pelmen.png) |
| Эту сцену свежий агент сделал по одной фразе | Пельмень танцует перед экраном, столбики прыгают в такт |

У каждой сцены свои место, свет и цвета. Это примеры, а не стиль движка: для своей задачи придумывай своё.

## Запустить у себя

Нужен [Rust](https://rustup.rs) 1.95 или новее. Для роликов в `.mp4` ещё нужен ffmpeg.

```
git clone https://github.com/kazah4359-lgtm/lepka3d
cd lepka3d
cargo install --path crates/app
lepka view examples/gpu.lepka
```

Своя сцена:

```
lepka new кот
lepka view кот.lepka
```

В окне есть поле «Скажи, что сделать». Оно запускает [Claude Code](https://code.claude.com/docs), если он установлен. Можно и по-другому: открыть `claude` в папке со сценой, `lepka new` уже положил туда инструкцию для него.

| Команда | Что делает |
|---|---|
| `lepka view кот.lepka` | живое окно |
| `lepka look кот.lepka` | картинки со всех сторон и отчёт словами |
| `lepka shot кот.lepka --fine 64` | картинка с честным светом |
| `lepka movie кот.lepka -o кот.mp4` | ролик |
| `lepka mesh кот.lepka -o кот.glb` | сетка для игр и Блендера, ещё `.obj` и `.stl` |
| `lepka guide` | весь язык сцен |

Мышь в окне: щелчок выбирает часть, второй щелчок берёт деталь внутри неё, выбранное можно тащить (с Shift по земле). Пустое место крутит вид, колесо приближает. Пробел останавливает, Ctrl+Z отменяет.

## Где проверено

На Windows с RTX 4090: команды, окно и ролики на видеокарте. На Linux: всё то же, но видеокарту там заменяла программа. На macOS код собирается и проходит проверки на GitHub, но окно руками ещё никто не открывал.

## Чего пока не умеет

Это первая версия, и до Блендера ей далеко:

- стекло и вода есть, но свет в них преломляется приблизительно;
- картинки кладутся в сцену плоскими, на кривое тело их не натянуть;
- нельзя открыть чужую модель: только то, что написано на языке сцен;
- нет физики ткани, волос и жидкости;
- сетка выгружается одним кадром, без анимации и без развёртки;
- честный свет считает процессор: картинка 1280x720 занимает от полминуты до нескольких минут;
- шрифт один, свой, из глины.

Как всё устроено и почему: [docs/DESIGN.md](docs/DESIGN.md). Агентам: [AGENTS.md](AGENTS.md).

Нужна точная деталь для 3D-принтера, а не персонаж? Для этого есть [Lepka CAD](https://github.com/kazah4359-lgtm/lepka-cad), его можно [попробовать в браузере](https://kazah4359-lgtm.github.io/lepka-cad/).

## Лицензия

Код открыт, но это не полностью свободная лицензия: [Business Source License 1.1](LICENSE).

- **Бесплатно:** тебе одному или команде до трёх человек, в том числе для заработка. Смотреть, менять и пробовать код может кто угодно.
- **Платно:** рабочее использование в команде от четырёх человек. Напиши в [Telegram](https://t.me/abuz_ai).
- Всё, что ты слепил, твоё: сцены, картинки, ролики, сетки.
- Через четыре года после выхода каждая версия переходит под GPL.

## In English

lepka3d is a 3D engine you talk to. An agent writes a short text file, the engine shows it live, and you change it by words or by hand. The geometry core, the renderer and the scene language are written from scratch in Rust, with no Blender or CAD kernel inside.

Bodies are clay (implicit surfaces), computed anew for every frame, so characters move without rigging, weights or topology. Any number can depend on time. Dragging a part rewrites that very number in the file. The engine reports in words what looks wrong, with the line, so an agent can check its own work without a screen.

```
cargo install --path crates/app
lepka view examples/gpu.lepka
lepka guide
```

Messages follow the system language; `LEPKA_LANG=en` forces English. It is an early version: no images on curved surfaces, model import or cloth yet. See [docs/DESIGN.md](docs/DESIGN.md) and [AGENTS.md](AGENTS.md).

For exact parts to print, see [Lepka CAD](https://github.com/kazah4359-lgtm/lepka-cad), which also [runs in the browser](https://kazah4359-lgtm.github.io/lepka-cad/).

**Licence:** [Business Source License 1.1](LICENSE), so the source is open to read but this is not an open-source licence. Free for one person or a team of up to three, commercial work included. Production use in a larger team needs a paid licence: write on [Telegram](https://t.me/abuz_ai). What you make with lepka3d is yours. Each version becomes GPL four years after its release.
