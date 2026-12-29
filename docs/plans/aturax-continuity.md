# Aturax build: continuidad

Archivo vivo. Cada sesión lo lee al empezar y lo actualiza al terminar un paso (marca la casilla, anota fecha y commit). Última actualización: **2026-12-29**.

## Estado actual

- **Rama de trabajo desde el 2026-12-22: `build/aturax-2.8`** = `build/aturax-2.7` + upstream **v2.8.2** (`ffe6e3d`). Subida a `origin`, pendiente de instalar. El esquema sigue en 28 (upstream en 26).
- Rama anterior: `build/aturax-2.7` = tu rama anterior + fusión con upstream **v2.7.0** (commit `eef9e6e`). Instalada en `D:\ThingMaker` (exe del 15-dic 21:18) y arrancando bien.
- Copia de seguridad de la rama anterior: `build/aturax-next` (no tocar). Otras copias: `backup/*`, `build/aturax`.
- Base de datos en **schema 28** (migraciones 27 y 28 son del quota fallback). Upstream oficial soporta hasta 26: **cualquier build oficial no abre esta base de datos** (panic al arrancar, exit `0xc0000409`). Origen del problema del 15-dic: el updater automático instaló la 2.7.0 oficial.
- (Resuelto en 1.1) fix de reanudación de sesiones antiguas (`commands/session.rs`, `storage/migrations.rs`, `storage/workspaces.rs`; NULL = desconocido y reanudable). Parche de respaldo en el scratchpad de la sesión del 15-dic. También sin seguimiento: `docs/big-thing/BRIEF.md`, `docs/plans/gemini-member-resources*`.

## Mapa de features

| Feature | Estado | Rama | PR upstream (Monteseu/ThingMaker) |
|---|---|---|---|
| Orden de proyectos/sesiones, equipo por defecto, tooltips de reset, composer, archivo por proyecto, ubicación de sesiones nuevas | Fusionado en upstream | varias | #19 #20 #21 #23 #28 #29 #39 |
| Salir de un equipo | En PR, sin revisar | `feat/session-leave-team` | #45 |
| Cambiar coordinador de equipo guardado (+ modelo del líder, + equipos por defecto en otro proveedor) | En PR, sin revisar | `fix/team-lead-switch` | #47 (sustituye #38, #46 cerrados) |
| Cuota por cuenta, no por proveedor | En PR, sin revisar | `feat/per-account-quotas` | #51 |
| Barra lateral igual en PC y móvil | En PR, sin revisar | `feat/share-sidebar-with-phone` | #52 |
| Test de permisos en Windows | En PR, sin revisar | `fix/sign-ins-test-windows` | #56 |
| Cuota por cuenta en el móvil | Hecho, sin PR (depende de #51) | `feat/phone-account-quotas` | - |
| Quota fallback (cambiar de cuenta del mismo proveedor) | Hecho fase A, sin PR | `feat/quota-fallback-phase-a` | - |
| Recursos de miembros Gemini | Solo diseño v3.1, 0 código. **Pausado** | `feat/gemini-member-resources` | - |

Comprobado el 15-dic con `git merge-tree` contra upstream v2.7.0: #45 #47 #51 #52 #56 se fusionan sin conflictos; `feat/phone-account-quotas` y `feat/quota-fallback-phase-a` tienen 2 conflictos cada una. Solo se comprobó que fusionan, no que los tests pasen.

Lo que añadió la 2.7.0 (no sustituye al quota fallback): cuenta atrás hasta el reset y "Continuar tras el reinicio" en la misma cuenta (`usageReset.ts`, `agents/limit_error.rs`). Solapamiento real: `acp/errors.rs` (nuestro límite tipado) y `limit_error.rs` (el suyo) leen el mismo error por dos caminos.

## Decisiones tomadas

1. La build personal es la prioridad; los PR son un extra que no depende de nosotros.
2. No reescribir los PR abiertos: siguen limpios sobre 2.7.0. El 15-dic se dejó un comentario en #45, #47, #51, #52 y #56 pidiendo revisión. Esperar respuesta.
3. #51 es la pieza clave: el móvil y el quota fallback dependen de él. No invertir más en esas dos hasta saber si #51 entra.
4. Quota fallback se queda solo en la build personal. No abrir PR hasta estabilizarlo; entonces partirlo en PR pequeños (cooldowns, resolver, cableado) con migraciones renumeradas.
5. Gemini recursos: pausado hasta que haya uso diario de miembros Gemini con recursos personalizados.

## Plan de trabajo

Marca cada paso al terminarlo, con fecha y commit.

### Fase 1: proteger lo que funciona
- [x] 1.1 Fix de reanudación commiteado en `build/aturax-2.7` (`94351bd`, 2026-12-15, con OK del usuario).
- [x] 1.2 Auto-actualización apagada (2026-12-15): `app_update_check` consulta, solo registra en el log la versión nueva y devuelve "sin actualización"; `app_update_install` se niega. Sin compilar aún: el crate de escritorio no compila desde una sesión; se verá al construir el instalador. Para ver versiones nuevas: `git fetch upstream --no-tags` y `git log HEAD..upstream/main`.
- [x] 1.3 Procedimiento de actualización a mano escrito (sección "Actualizar a una release nueva de upstream", 2026-12-15).
- [x] 1.4 Copia consistente de la base de datos (2026-12-15): `%APPDATA%\dev.thingmaker.desktop\backups-aturax\thingmaker.v28.2026-12-15.db`, schema 28, `integrity_check` ok, hecha con la API de backup de SQLite con la app abierta. Existe además `thingmaker.v26.bak.db` (14-dic), la copia automática previa a la migración 27. Repetir antes de cada cambio de schema.

### Fase 2: limpieza
- [x] 2.1 (2026-12-15) Borradas 9 ramas locales ya dentro de upstream/main (`git branch -d`, que se niega si no están fusionadas): `feat/new-sessions-default-placement` (c40d544), `feat/project-default-team` (c65b84f), `feat/sidebar-project-order` (68ed77d), `feat/sidebar-session-order` (28e0bf3), `feat/usage-reset-tooltip` (01e5d03), `fix/composer-team-overflow` (07563e5), `fix/project-archive-disclosure` (ef5b876), `tmp-base` (03564a3), `pr51-clean` (9128c27). Recuperables con `git branch <nombre> <sha>`.
- [x] 2.2 (2026-12-15) Borrados los tres worktrees (`-wt-lead`, `-wt-share`, `-wt-gemini-resources`) y sus carpetas. Antes se quitaron los enlaces (`-wt-share` y el de Gemini apuntaban a `node_modules` y `dist` del repo principal) para no tocarlo; el principal quedó intacto. El trabajo de Gemini vive en `wip/gemini-member-resources` (`ca35ab0`, WIP sin compilar ni probar; incluye el plan y las evidencias). El stash `session-leave-team` toca `TeamEditor.tsx`, `settings.ts` y `teamChip.test.tsx` (entrada "sin equipo" en el menú del chip), **no está en la build** y se conserva como rama `wip/team-editor-solo`; el stash sigue sin borrar. Decidir si se rescata.
- [x] 2.3 (2026-12-15) Archivadas como tags `archive/build-aturax` (3417162), `archive/backup-build-aturax` (51ab3ef), `archive/backup-build-aturax-pre-2.6.0` (dba9927) y `archive/backup-uncommitted-2026-11-29` (cc23825); ramas locales borradas. `origin/build/aturax` sigue en el remoto. `build/aturax-next` se queda como copia de lo instalado antes de 2.7.
- [x] 2.4 (2026-12-15) `docs/big-thing/BRIEF.md` añadido a git (sin secretos; lo adjunta ThingMaker a cada tarea de worker).

### Fase 3: estabilizar el quota fallback
- [x] 3.1 (2026-12-15) `acp/errors.rs` (`map_rpc`, la negativa tipada) ahora saca el reset de `limit_error::reset_at_unix_ms`, que usa las mismas ventanas que la cuenta atrás de upstream: la más tardía de las llenas, si no la más temprana. Antes leía `resetsAt` solo como entero y un ISO caía al texto. Test nuevo `the_typed_refusal_reads_the_full_window_not_the_later_one`. Verificado: `cargo check -p thingmaker-supervisor --lib --tests` compila; los tests de Rust NO se han ejecutado (sin `link.exe` en la sesión).
- [x] 3.2 (2026-12-15) **Corrección de una valoración anterior**: dije que los tests de integración del fallback no estaban; sí están. `tests/delegation.rs` tiene `quota_fallback_parallel_start_refusals_share_one_cooldown_and_each_open_a_fresh_worker`, `..._revalidates_the_substitute_before_launch`, `..._skips_cooled_accounts_and_returns_to_primary_after_expiry`, `..._gemini_checks_only_the_requested_model_pool`, `..._exhaustion_names_the_earliest_reset`, `..._rotates_only_when_the_refused_turn_did_no_work` y `..._off_keeps_the_existing_reroute_to_another_worker`; `combo.rs` cubre precedencia, resets manuales y persistencia con reapertura; `migrations.rs` cubre `can_resume_native` entre cuentas; `tests/bigthing.rs` y `claude_peer.rs` tienen casos propios. Los tests del resolver son 3 pero densos. No hay que escribir tests nuevos; falta **ejecutarlos** (ver "Pendiente de verificar"). `cargo check -p thingmaker-supervisor --lib --tests` compila todos los tests.
- [x] 3.3 (2026-12-22) Probado con las dos cuentas reales de Claude (`tests/real_quota_fallback.rs`, opt-in, Haiku): con la principal marcada como agotada en memoria, el trabajo corre en la segunda y el siguiente vuelve a la principal. **Sin probar:** una negativa real de una cuenta agotada de verdad, el chat y Big Thing con cuentas reales, y Codex/Gemini (solo hay una cuenta de cada).
- [x] 3.4 (2026-12-15) Las ramas `feat/quota-fallback-phase-a` y `feat/phone-account-quotas` no se fusionan: su contenido ya vive en `build/aturax-2.7` con otros SHA (se compararon con `git cherry`; las que quedan sin equivalente son los 2 commits de #51, cuya versión en la build es un superconjunto). Se dejan como referencia; la fuente de verdad es la build. Los 2 conflictos con 2.7.0 solo importan si algún día se abren PR desde ellas.

### Fase 4: PR y upstream (según respuesta)
- [ ] 4.1 Revisar los PR cada pocos días: `gh pr list --repo Monteseu/ThingMaker --author Aturax`.
- [ ] 4.2 Si #51 entra: abrir PR de la cuota por cuenta en el móvil. Si lo rechazan: decidir si móvil y fallback viven solo en la build.
- [ ] 4.3 Si el fallback va a upstream: renumerar migraciones, partir en PR pequeños, cada uno con sus tests.

### Fase 5: aparcado
- [ ] 5.1 Gemini recursos (`docs/plans/gemini-member-resources.md`): retomar solo si hay uso real. Irá contra `main`, no contra esta build.
- [ ] 5.2 Fallback entre proveedores, umbral preventivo y editor de cadena (Fase B de `docs/plans/quota-fallback.md`).

## Actualizar a una release nueva de upstream

La app ya no se actualiza sola (paso 1.2). Cuando salga una versión nueva:

1. `git fetch upstream --no-tags` y `git log --oneline HEAD..upstream/main` para ver qué trae. Mirar si cambia `SCHEMA_VERSION` o añade migraciones con los mismos números que las nuestras (27, 28).
2. Copia de la base de datos si hay cambio de schema (ver 1.4).
3. Rama nueva desde la actual: `git switch -c build/aturax-X.Y`, y `git merge upstream/main`. Resolver conflictos; los habituales están en `App.tsx`, `QuotaRecovery.tsx`, `projection.ts` y `session_actor.rs`.
4. `npx tsc --noEmit -p tsconfig.json` y `npx vitest run` en `apps/desktop`, más `cargo check -p thingmaker-supervisor`.
5. Instalador desde PowerShell externo con ThingMaker cerrado (ver "Cómo trabajar"). Comprobar la fecha del exe y que arranca.
6. Registrar aquí el resultado.

## Pendiente de verificar en la próxima build

(Corregido el 2026-12-22: desde una sesión SÍ se pueden compilar y ejecutar los tests de Rust, también los del crate de escritorio, cargando antes `C:\Program Files\Microsoft Visual Studio\18\Community\Common7\Tools\VsDevCmd.bat` y poniendo un Python real en el PATH.) En **cada** build, desde el PowerShell externo y antes o después de instalar, lanzar:

- `cargo test -p thingmaker-supervisor --lib --target x86_64-pc-windows-msvc`; usar el script `E:\Proyectos\rust-toolchain\run-supervisor-tests.ps1` (evita el `NativeCommandError` de PowerShell 5.1) y pegar aquí el resultado.
- Confirmar que el crate de escritorio compila: lo hace `build-thingmaker.ps1`, pero comprobar que no falla en `commands/update.rs` (paso 1.2).

Resultado del 2026-12-16 (script `E:\Proyectos\rust-toolchain\run-supervisor-tests.ps1`, `cargo test -p thingmaker-supervisor --lib`): **498 pasan, 2 fallan, 7 ignorados**. Los 2 fallos son los conocidos de Windows (`images_mcp::arguments_become_a_request_on_an_installed_model`, `ultrareview::checkout::...git_lfs...`). `the_typed_refusal_reads_the_full_window_not_the_later_one` (3.1) y `a_failed_quota_cooldown_migration_rolls_back_its_table` pasan. Quedan por ejecutar los tests de integración (`--tests`) y los del crate de escritorio.

- **Encargos interrumpidos y espera a la cuota** (`f82498c`, `cb94a61`, `37598a9`), por comprobar con el uso:
  - Reinicio de ThingMaker tras una actualización.
  - Límite de cuota real sin responder en modo "Pregúntame": deben reanudarse solos el encargo de un worker y la conversación principal.
  - macOS y Linux, y un apagado real de Windows con un encargo en marcha.
  - Resto de `fa961b7` (recursos propios de workers Gemini).
  - Límites conocidos: "Google AI Ultra for Business" no se acepta como plan; tras reenlazar un paso de Big Thing, muestra el proveedor del worker anterior.

## Cómo trabajar

- Compilar el instalador: PowerShell **externo**, con ThingMaker cerrado: `E:\Proyectos\rust-toolchain\build-thingmaker.ps1 -Install`. Desde una sesión de agente no compila (se cuelga o falta `link.exe`). Después comprobar que `D:\ThingMaker\thingmaker-desktop.exe` tiene la fecha de hoy.
- Verificación desde una sesión: `npx tsc --noEmit -p tsconfig.json` y `npx vitest run` en `apps/desktop`; `cargo check -p thingmaker-supervisor --target x86_64-pc-windows-msvc` con `CARGO_HOME=E:\Proyectos\rust-toolchain\cargo-home` y `RUSTUP_HOME=...\rustup-home`.
- Fallos conocidos en Windows sin relación con nuestros cambios: `images_mcp::arguments_become_a_request_on_an_installed_model`, `ultrareview::checkout::...git_lfs...`, y tres tests de integración (ver `quota-fallback-feature.md` en la memoria).
- Antes de borrar una rama o worktree, mirar si tiene `target/` con algo útil.

## Registro

- 2026-12-29: **PR #72 abierto a upstream con los encargos interrumpidos** (`a90247f`, rama `feat/interrupted-jobs`, worktree `E:\Proyectos\ThingMaker-wt-jobs`). Sin comentarios ni revisiones aún.
  - CI: `runtime` falla por `runtime/web/sign-ins.test.mjs` (permisos 0600 en Windows), que el PR no toca; falla igual en `main` desde al menos el 17-dic y en #70 y #71. En esta build ya está arreglado (`b04132e`). `windows` pasa.
  - Probado en la app: variante Dev (debug) de la rama del PR, con perfil aislado y un proveedor simulado, sin gastar cuota. Matar la app con `job-1` en marcha, abrirla, entrar desde el aviso y pulsar "Relanzar" (dos clics seguidos): sale un solo `job-2`, termina, el coordinador recibe el cambio de nombre y no queda nada pendiente. Archivar una conversación con un encargo cortado quita el aviso.
  - Traído a `build/aturax-2.8` (`79598ec`): `archiveSession` recarga los encargos interrumpidos también sin `continuedAs`. Pasan `tsc` y los 1027 tests de interfaz; sin instalar.
  - Compilar Dev desde una sesión de agente funcionó (2 min 53 s, `tauri build --debug --no-bundle`). El instalador de release no se ha intentado.
- 2026-12-29: **Siguiente: PR a upstream con los encargos interrumpidos** (`f82498c` y los arreglos de `cb94a61`; ver también `37598a9`). Rama nueva desde `upstream/main` (`681650d`, v2.8.2). `f82498c` choca al menos en `commands/delegation.rs`, `src-tauri/src/lib.rs`, `SessionPanel.tsx`, `ipc.ts` y `styles.css`: hay que separar lo que depende del quota fallback y de #51, que no están en upstream. Hecho: es el PR #72 (entrada de arriba).
  - Hecho hoy: `01daca1` (un esfuerzo guardado distinto del nivel del modelo impedía abrir Gemini) y `9633ff9` (dictado en Windows con el foco en el WebView). PR #70 y #71 abiertos. Los dos commits están sin subir a `origin/build/aturax-2.8` y sin instalar en el PC. Pasan los tests de Gemini y `cargo check` del escritorio; sin probar en la app. Hasta instalar, el esfuerzo de Gemini en Ajustes debe quedar en "Predeterminado"; el usuario no ha confirmado aún que así abra la sesión.
  - La cuota de Gemini dejó de leerse porque `~/.gemini/antigravity-cli/cache/onboarding.json` quedó lleno de ceros, probablemente por un apagado brusco: `agy` volvía a pedir su configuración inicial. Se arregla ejecutando `agy` y terminándola.
  - Móvil: la app lleva las pantallas dentro del APK, así que actualizar el PC no la actualiza. APK recompilado desde `60a006c` e instalado en el Pixel. En Windows: `vite build --mode remote` en `apps/desktop`, copiar `dist-remote` a `apps/android/app/src/main/assets`, `gradlew assembleRelease` con `JAVA_HOME` en el JDK 17 y `ANDROID_HOME`, y `phone_install`. Aparcado: decidir la cuota agotada y relanzar encargos desde el móvil.
  - Para comprobar una rama en un worktree nuevo, `cargo check` del escritorio necesita copiar antes `apps/desktop/dist*`; se puede compartir `target` con `CARGO_TARGET_DIR`.

- 2026-12-24: subidos 6 commits (`dbd87de` a `37598a9`) a `origin/build/aturax-2.8` e instalados. Probado en la app: abrir ThingMaker dos veces deja solo uno; cerrar con un encargo en marcha lo conserva y, al relanzarlo, recibe un número nuevo, se ejecuta una vez y desaparece de `openJobs`. Decisiones del usuario: nada se relanza solo tras un cierre; un Big Thing con un encargo interrumpido espera a que se relance o se descarte; en "Pregúntame", sin respuesta se espera a la cuota y la respuesta del usuario manda. Objetivo `encargos-interrumpidos` cerrado.

- 2026-12-22: fusionada upstream 2.8.2. Conflicto real solo en `delegation/jobs.rs`; `App.tsx` chocaba por CRLF y vuelve a LF. Autopilot + fallback: primero se prueban las demás cuentas, solo se espera si no queda ninguna; si el worker ya pudo hacer algo, espera en su misma conversación; tras la espera todas las cuentas vuelven a contar (2 tests nuevos). Resultados: `tsc` limpio, 982 tests de interfaz, escritorio 91 ok, supervisor (unitarios e integración) con 3 fallos, todos de Windows: `images_mcp::arguments_become...`, `ultrareview...git_lfs...` y `catalogs a_local_bare_repository...` (los dos últimos por CRLF). `an_orchestrator_delegates_over_mcp...` NO era un fallo de Windows: la aserción estaba desfasada por #51; corregida aquí y en el PR. #51 puesto al día con 2.8.2 (`246ee1c`); su CI depende de #56.

- 2026-12-16: instalador compilado e instalado desde el PowerShell externo con `5b0e002` (`target/installed-build.txt`). `D:\ThingMaker\thingmaker-desktop.exe` con fecha 00:15; arranca (log `desktop state initialized`, schema 28 sin error). Con eso compila el crate de escritorio, incluido `update.rs` (1.2). Tests de Rust: 498 ok, 2 fallos conocidos. Pendiente: Fase 4 (respuesta de upstream a los PR) y Fase 5 (aparcado).

- 2026-12-15 (incidente): al borrar los worktrees `-wt-share` y `-wt-gemini-resources`, que tenían enlaces (junctions) a `node_modules` del repo principal, quedó vacío `packages/contracts` del principal (fuentes y `node_modules`). Los fuentes se restauraron con `git checkout -- packages/contracts` (estaban commiteados, sin pérdida) y los enlaces con `pnpm install --offline --frozen-lockfile --force`. Verificado: `tsc` limpio y 961 tests pasando. Lección: antes de borrar la carpeta de un worktree, listar y quitar sus enlaces (`Get-ChildItem -Recurse -Attributes ReparsePoint`) y comprobar después `git status` del principal.

- 2026-12-15: la 2.7.0 oficial no abría por el schema 28. Se creó `build/aturax-2.7` fusionando upstream 2.7.0 (3 conflictos resueltos en `App.tsx`, `QuotaRecovery.tsx`, `projection.ts`). Instalada y verificada. Comentarios de estado puestos en los PR #45, #47, #51, #52 y #56. Se escribió este archivo.
