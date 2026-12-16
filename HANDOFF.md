# GameUP T5 Handoff (2026-12-16)

Передача для продовження задачі **T5 (C6) — TUI**. Прочитай цей файл,
потім `AGENTS.md`, `SPEC.md` (C6), `PLAN.md` (T5), `PROGRESS.md`.
Після використання файл видалити або заархівувати (це одноразова передача,
а не постійна документація репо).

## Mission

Продовжити T5 від коміта `92bc37f` (master). Мета: TUI на ratatui +
crossterm поверх існуючого library core, без CLI-субпроцесів.

## Current state

- **Committed `92bc37f`**: UI-незалежний state/model шар `src/tui/model.rs`
  + 19 headless-тестів у `tests/tui_model.rs`. Повний прогін на цьому коміті:
  **67 green** (33 unit + 15 integration + 19 tui_model). Clippy по
  `src/tui/` і `src/format.rs` чистий.
- **Working tree (UNCOMMITTED, червоний за TDD-дизайном)**: додано 5 нових
  тестів срізу 6 (мишачі кліки) у `tests/tui_model.rs`. Файл **не компілюється**,
  бо `Model` ще не має `set_size`/`regions()`. Це червоний стан — **не видаляти
  тести**, а реалізувати API під них (деталі нижче, розділ Slice 6).
  Назви тестів: `mouse_clicks_map_to_menu_tabs_rows_and_buttons`,
  `mouse_click_toggles_option_rows_and_starts_plan`,
  `mouse_clicks_scroll_select_and_toggle_on_plan_screen`,
  `mouse_clicks_resolve_confirmation_and_result_screens`,
  `mouse_clicks_drive_cleanup_and_error_screens`.
- Більше нічого забрудненого: `git status` крім `HANDOFF.md`/цього срізу — чистий.

## Agreed decisions (з цією сесією, з користувачем)

1. **Test seams для T5** (підтвердив користувач): headless-тести моделі
   (crossterm-події → стани), `UpdateEvent` → стан моделі, **плюс pty-тест
   повного event loop** (користувач явно обрав pty, не лише key-synthesis).
2. **Точка входу**: голий `gameup` (без підкоманди) запускає TUI; підкоманди
   `plan/update/install/create-torrent/seed/cleanup` лишаються. Варіант
   `gameup tui` НЕ робити.
3. **Peers/DHT/LSD рядки в Options TUI — лишаються** (ревьюло оцінило як
   borderline scope creep, але виправдано: magnet-URI практично потребують DHT,
   C8 вимагає explicit peers для private networks, CLI вже має ці прапорці).
4. **Verify flow відкладено до ядра T8** (C6 його не вимагає; PLAN.md T5/T8
   вже відредаговано з этим уточненням — не повертати verify в T5).
5. **Користувач забороняє шукати від кореня ФС `/`** — триматись меж проєкту
   та `$HOME/.cargo`. За це вже було попередження.
6. **Відповідати користувачу українською** (він пише українською).
7. Перед продовженням — **коротко узгодити план з користувачем** (він уже
   вказав, що агенти занадто самовпевнено йдуть далі без звістки).

## Model layer (comitted, як влаштовано)

`src/tui/model.rs` — чиста машина станів, нуль IO, нуль термінала.

- **Екрани** (`Screen`): Main, Source, Target, Prefix, Options, Working, Plan,
  Result, CompletionPrompt, Cleanup, Help, Error.
- **Меню**: `MENU_ITEMS = ["Update", "Install", "Cleanup", "Help", "Quit"]`;
  на Main: Up/Down/j/k — навігація, Enter — активувати, `q` — Quit.
- **Форми**: Source (режими Archive/Torrent перемикає Tab; ввід шляху),
  Target, Prefix (опційний). Enter на непорожньому poli — далі; порожній —
  status-hint. Esc — крок назад, збереження введеного.
- **Options** (`OptionRow` enum + `label()` для view): ForceReinstall,
  Manifest, DeleteOrphans (default ON), LowSpace (увімкнення лише через
  `Confirm::LowSpaceRisk`), Dht, Lsd, Peers (текстовий ввід,
  `peers_text()`, парситься split_whitespace у `RunRequest.peers`).
  Рядки: `option_rows() -> &[OptionRow]` (archive — перші 4, torrent — усі 7).
- **Модальні підтвердження** (`Confirm`): LowSpaceRisk, InstallReplace,
  Deletion{count}, Cleanup{count}. Поки відкриті — перехоплюють усі клавіші:
  `y/Y` → yes; `n/N/Esc/Enter` → no (Enter = safe default "ні").
- **Команди фронт-енду** (`Command`, модель сама нічого не виконує):
  `Quit`, `LoadCleanup`, `Plan(RunRequest)`, `TargetCheck{target}`,
  `Run(RunRequest)`, `CleanupNow`, `CleanWorkNow`, `DeferWork`.
- **`RunRequest`** — знімокформи: action, source_mode, source, target, prefix,
  force_reinstall, manifest, delete_orphans, low_space (вже підтверджений),
  confirm_delete, keep_files, dht, lsd, peers.
- **Вхід у модель**: `handle_key(KeyEvent)`, `handle_mouse(&MouseEvent)`,
  `apply_event(&UpdateEvent)`, `apply_plan_result(Result<PlanOutcome,String>)`,
  `apply_run_result(Result<RunOutcome,String>)`, `apply_target_check(TargetState)`,
  `apply_cleanup_list(Vec<PathBuf>)`, `apply_cleanup_done(CleanupReport)`,
  `apply_work_done(String)`, `set_completion_prompt(bool)`.
- **Аксесори для view/тестів**: `screen()`, `main_selection()`, `action()`,
  `source_mode()`, `source_text()`, `target_text()`, `prefix_text()`,
  `status()`, `options() -> &OptionsState`, `options_selection()`,
  `peers_text()`, `option_rows()`, `confirm()`, `working() -> &WorkingState`,
  `plan_view() -> Option<&PlanView>`, `result() -> Option<&ResultView>`,
  `error_text()`, `keep_selection() -> &BTreeSet<PathBuf>`, `cleanup_items()`.
- **Типи результатів**: `PlanOutcome::{Selective{plan}, Reinstall{plan,format,
  reason}, TorrentNonZip{message}}`; `RunOutcome::{Selective(UpdateReport),
  Reinstall(ReinstallReport)}`; `WorkingState{phase, log, status_line,
  file_index/total, current_file, bytes_done/total}`; `PlanView{outcome,
  scroll, section: PlanSection::{Changes,Deletions}, selection}`.
- **План-екран**: Up/Down — курсор у секції, Tab — Change↔Deletions,
  Space — toggle keep у рядку видалень, PageUp/PageDown — scroll
  (клавіатурний еквівалент колеса), Enter — run або Deletion-confirm (лічить
  лише unkept-файли; якщо все kept — run одразу), Esc — назад в Options.
- **Install-флоу**: Options Enter → `TargetCheck`; `NonEmpty` →
  `Confirm::InstallReplace`; yes → `begin_plan()` (ВАЖЛИВО: екран Working +
  phase Planning — це був баг з ревью, уже виправлено, є регрес-тест).
- **Completion prompt**: після Result, якщо `completion_prompt && work_data`
  (torrent-ран), екран CompletionPrompt: y → `CleanWorkNow`, n/Esc →
  `DeferWork`; потім фронт-енд кличе `apply_work_done(status)`.
- **Помилки**: `fail()` → Error-екран; dismiss (Enter/Esc/q) → `finish_flow()`
  (чистить plan/keep/working/work_data) → Main.
- **Текстові вводи**: `Ctrl/Alt`-модифіковані Char не вводяться (вже реалізовано
  в `apply_text_key`).

## Slice 6 — миша (ПОТОЧНИЙ, тести вже червоні)

Тести в `tests/tui_model.rs` вимагають від моделі:

- `model.set_size(width: u16, height: u16)`; default-розмір (80, 24).
- `model.regions() -> Regions` з pub-поляМИ (типи `ratatui::layout::Rect`):
  - `menu: Vec<Rect>` — по одному на пункт меню;
  - `source_tabs: [Rect; 2]` — [Archive, Torrent];
  - `input: Rect` — ввід поточної форми (Source/Target/Prefix);
  - `option_rows: Vec<Rect>` — по одному на рядок Options;
  - `plan_changes: Rect`, `plan_deletes: Rect` — області списків плану;
  - `primary: Rect`, `secondary: Rect` — кнопки Continue/Start/OK/Yes/Clean
    та Back/Cancel/No;
  - `confirm_yes: Rect`, `confirm_no: Rect` — кнопки модального вікна.
- `handle_mouse(&MouseEvent)` (клік = `MouseEventKind::Down(MouseButton::Left)`):
  - Main: клік по рядку меню → вибрати + активувати (повертає команду);
  - Source: клік по tab → перемкнути режим; клік по input → курсор у позицію
    `(column - rect.x)`;
  - Target/Prefix: клік по input → курсор;
  - Options: клік по checkbox-рядку → вибрати + toggle; клік по peers-рядку →
    вибрати + курсор;
  - Plan: клік по `plan_changes` → вибрати рядок (`scroll + (y - rect.y)`);
    клік по `plan_deletes` → вибрати + toggle keep; `primary` →
    `start_run_or_confirm_deletion()`; `secondary` → Options; колесо
    ScrollUp/Down → scroll (уже реалізовано);
  - Result: `primary` → `dismiss_result()`;
  - CompletionPrompt: `primary` → `CleanWorkNow`; `secondary` → `DeferWork`;
  - Cleanup: `primary` → confirm-діалог або hint (винести Enter-логіку у
    `cleanup_confirm()`); `secondary` → Main;
  - Help: колесо → `help_scroll` (додати поле + аксесор); `secondary` → Main;
  - Error: `primary` → dismiss;
  - Якщо відкритий confirm: `confirm_yes`/`confirm_no` →
    `resolve_confirm(true/false)`.
- Додати `TextInput::set_cursor(usize)` (clamp до довжини).
- винести спільний метод `toggle_keep_row(row)` для Space (клавіатура) і
  кліка (миша).

**Чернетка layout-а** (тримати консистентною із view; w,h — розмір термінала):
заголовок y=0, status y=h-1; menu-рядки `Rect(2, 3+i, w-4, 1)`; tabs
`Rect(2,1,16,1)` і `Rect(19,1,16,1)`; form input `Rect(2,3,w-4,1)`; option
rows `Rect(2,3+i,w-4,1)`; план: контент `h-5` починаючи з y=3, діляти
навпіл (changes зверху, deletes знизу); `primary Rect(w-12, h-2, 10, 1)`;
`secondary Rect(w-24, h-2, 10, 1)`; confirm-модалка 40x7 по центру:
`yes Rect(mx+6, my+4, 12, 1)`, `no Rect(mx+22, my+4, 12, 1)` де
`mx=(w-40)/2, my=(h-7)/2`.

Коли всі тести зелені (`cargo test`, має бути 72), clippy по `src/tui`
чистий — зробити коміт.

## Slice 7 — view + event loop + вхід CLI

- `src/tui/view.rs`: рендер ratatui; геометрія — ТІЛЬКИ з `model.regions()`
  (єдине джерело істини для view і hit-testing). Екрани: меню, форми з
  підписами/підказками, Options з `OptionRow::label()`, Working (прогрес-бар
  file_index/file_total, bytes, log, status_line), Plan (списки зі scroll,
  keep-позначки, disk-рядки з `PlanSummary`), моданлки з текстами
  (LowSpaceRisk: non-atomic warning; InstallReplace; Deletion{count};
  Cleanup{count}), Result (title+lines), CompletionPrompt, Cleanup, Error,
  статус-рядок + help-hint у нижній рядок.
- **Help-екран = документація клавіш/миші/підтверджень (вимога C6 Ready)**:
  тримати рядки довідки в ОДНОМУ місці (const у model або view) і
  синхронізувати з реальною обробкою клавіш моделі.
- `src/tui/app.rs`: crossterm setup/teardown (`enable_raw_mode`,
  `EnterAlternateScreen`, `EnableMouseCapture`; відновлення на всіх шляхах
  виходу, panic-safe через hook або scopeguard); цикл: `event::poll(~100ms)` →
  `handle_key`/`handle_mouse`/`Resize`→`set_size` → виконати `Command`;
  `rx.try_recv()` → `apply_*`.
- **Воркери (threads + `mpsc::SyncSender`)**, `Progress`-колбек шле
  `event.clone()` у канал:
  - `Plan(req)`: локальний архів — `reinstall::detect_format` → ZIP без
    force: `updater::plan_from_local_archive` → `PlanOutcome::Selective`;
    інакше `reinstall::plan_reinstall` → `Reinstall{plan, format:
    plan.format.label(), reason}`. Torrent: прочитати `.torrent`-файл у bytes
    або magnet-рядок → `TorrentSourceSpec`; WorkDir через `TemporaryGuard`
    (як `WorkDir` у `main.rs`: XDG_CACHE_HOME/~/.cache/gameup, `work-<pid>`);
    `TorrentConfig{save_dir=work, listen_port=torrent::pick_free_port(),
    initial_peers=req.peers, enable_dht, enable_lsd, enable_upnp:false,
    timeout}`; `TorrentReader::open`; формат з імені
    (`reinstall::format_from_name`) інакше magic-байти; ZIP →
    `updater::plan_from_open_torrent` → Selective; інакше →
    `TorrentNonZip{message}` (як текст CLI `cmd_plan`).
  - `Run(req)`: локальний ZIP → `updater::selective_update_from_archive`;
    інакше → `reinstall::reinstall_archive`. Torrent →
    `updater::update_from_torrent_auto(spec, config, target, &selective,
    &reinstall_opts, req.force_reinstall, &progress)`; результат
    `UpdateOutcome::Selective(report)` → `RunOutcome::Selective`,
    `Reinstall(report)` → `RunOutcome::Reinstall`; помилка →
    `Err(e.to_string())`.
  - Мапінг опцій: `SelectiveOptions{include_prefix, delete_orphans,
    deletion: DeletionOptions{keep_files: req.keep_files, confirm_delete:
    req.confirm_delete}, use_manifest: req.manifest, disk:
    DiskBudgetOptions{low_space_mode: req.low_space, confirm_low_space_risk:
    req.low_space, available_space_override: None}}`; `ReinstallOptions`
    аналогічно (deletion/manifest/disk + `ToolConfig`).
  - `TargetCheck`: `std::fs::metadata` → Missing/Empty/NonEmpty/NotADirectory/
    Error(String).
  - `LoadCleanup`: `DeferredCleanup::load_optional(~/.cache/gameup/deferred-
    cleanup.json)` → `apply_cleanup_list(items)`.
  - `CleanupNow`: `registry.cleanup()` → `apply_cleanup_done(report)`;
    прибрати registry-файл (як `cmd_cleanup` у main.rs).
  - `CleanWorkNow`: `guard.cleanup_now()` → `apply_work_done("Cleaned
    temporary work data (N bytes).")`; `DeferWork`: зареєструвати шлях у
    `DeferredCleanup` + save + `guard.defer_cleanup()` → `apply_work_done(
    "Temporary work data kept for later cleanup.")`.
  - WorkDir живе від torrent-плану до кінця рану (обидві фази потребують
    save_dir); після рану — прибирання згідно з вибором користувача.
- Settings: `AppSettings::load_optional(~/.config/gameup/settings.json)` →
  `model.set_completion_prompt(settings.completion_prompt)`.
- `main.rs`: `command: Option<Command>`; `None` → `gameup::tui::run()`
  (io::Result → anyhow). Існуючі підкоманди не чіпати. **Інтеграційний тест
  `front_ends_use_library_core_without_cli_subprocesses` забороняє
  `std::process::Command`/`Command::new` у main.rs** — не використовувати.
- Ctrl+C: у loop'і, коли нічого не виконується → Quit; під час рану
  ігнорувати (пояснити в help).
- Перевірка: `cargo build`, повні тести, clippy; ручний smoke: запустити
  голий `gameup` у справжньому терміналі.

## Slice 8 — pty-тести + чекліст + документація

- `tests/tui_pty.rs`: бінарник через `env!("CARGO_BIN_EXE_gameup")`; pty через
  `libc` (доступний у integration-тестах): `openpty`, `TIOCSWINSZ` (80x24) на
  master ДО exec, fork; child: `setsid`, `TIOCSCTTY`, `dup2(slave→0,1,2)`,
  exec; parent: писати байти клавіш, читати master з таймаутом, стверджувати
  підрядки виводу (пункти меню, навігація, help, quit); `waitpid` + cleanup.
  Якщо cần — ставити `TERM` у child env.
  - Тест 1: запуск → меню → Down/Enter в Update → Esc → `q` → вихід.
  - Тест 2 (stretch): повний plan-флоу з реальним zip-фікстуром (деп `zip`
    уже є в dev-dependencies) → екран плану показує зміни → quit.
- Ручний чекліст (док у `docs/tui-checklist.md` або секція README): таблиця
  клавіш, миша, флоу підтверджень; прогнати проти локального архіва і
  loopback-torrent (приклад: `torrent::create_torrent_bytes` +
  `Seeder::start` як в integration-тестах; у TUI вказати peer у Peers-рядку).
- Оновити `PROGRESS.md` (T5 done), фінальний code-review, коміт. **Не push.**

## Environment / build notes

- Rust edition 2024. Додані deps: `ratatui 0.30.2`, `crossterm 0.29.0`.
  crossterm 0.29 API: `MouseEventKind::Down(MouseButton::Left)/Up/Drag/Moved/
  ScrollUp/ScrollDown`; `KeyEvent::new(code, modifiers)`; `MouseEvent{kind,
  column, row, modifiers}`; `Rect::contains(Position{x,y})` у ratatui.
- Warning "unused dependency ratatui" — очікуваний, доки view не
  використовує ratatui; зникне після срізу 7.
- Build вимагає libtorrent-rasterbar + Boost headers (у цьому оточенні є;
  `cargo test` проходить).
- Baseline clippy-warning'и в старих файлах (updater/torrent/settings/
  reinstall/integration) — НЕ чіпати; новий код тримати clippy-clean.
- Git: master, HEAD `92bc37f`. **Ніколи не робити `git push`.**

## Workflow rules (з AGENTS.md, чинні)

- TDD red→green на сріз; після кожного завершеного срізу — оновити
  `PROGRESS.md` і зробити коміт (код+доки); перед комітом — тести і
  code-review (skill `code-review`); жодного push.
- Перед роботою — короткий план; при суттєвих відхиленнях — узгодити з
  користувачем (він чувся до самовпевненого продовження без звістки).
- Відповідати українською. Не шукати від `/`.