# Windows · карта интерфейса и MCP

Начальная карта Win14 по объявлениям инструментов. Для всех имён в таблице добавить префикс `desktop_`. Наличие инструмента не подтверждает полный паритет. Для изменения брать свежие токены, соблюдать режим доступа и отдельно читать результат. Предпросмотр не выполняет запись.

| Действие | Команда или инструмент | Состояние после действия |
|---|---|---|
| Изменить масштаб интерфейса | preferences_control с ключом interfaceZoomPercent или команды interface-zoom-in, interface-zoom-out, interface-zoom-reset | preferences и views.windowStates. Для видимых окон после обработки сообщений scaleFactor ≈ native.dpi / 96 × interfaceZoomPercent / 100. restoreSize и restoreOffset не зависят от этой настройки |
| Скрыть имя документа в заголовке главного окна | preferences_control с ключом mainWindowTitle | preferences и status.windowTitle без view, независимо от statusBar |
| Сверить установленный комплект Windows x64 | updates, затем update_control с token и operation=inspectInstall | updates до phase=installReport. Проверить installation.consistent, issues, windowsX64Images, licenses, candidate и справочные notFoundInSystem32 и webView2 |
| Создать или сменить хранилище, изменить список недавних папок | Вручную в интерфейсе, за пределами выбранной папки MCP | state сообщает openingVault и creatingVault. Для другого хранилища нужен отдельный сеанс. Список путей через MCP не передаётся |
| Прочитать действия вкладки без смены фокуса | view_menu с view из views, затем тот же view и nextOffset в offset | pin для pin_view, reveal для reveal_view, copyFormats для copy_view, compareVersions для проверки через conflicts. Для главных вкладок документов, отдельных редакторов и окон Canvas, Bases и PDF moves содержит подписи, tool и arguments из меню переноса. В отдельном редакторе before и after используют визуальный порядок вместе с пустыми вкладками. При moveBlockedReason дождаться завершения действия. Проверить merge перед объединением, после переноса заново прочитать views |
| Создать связанный вид заметки или уже связанной вкладки | link_view с view из views и target из view_menu.linkTargets. sameWindow открывает вкладку, newWindow создаёт отдельное окно | Дождаться windowPending=false в views и найти новый вид с тем же saveOwner. В главном окне исходная вкладка активируется, возможно автосохранение. Поле dispatched подтверждает только вызов |
| Открыть «Ещё действия с заметкой» | focus_view с view и moreNoteActions=true для обычной заметки главного окна, без source=true | tabMenuOpen и новый view. Сверить с tab_menu, брать token из свежего ответа |
| Найти диалог главного окна | state | dialogBlocked, dialogs с kind, read, controls и pending. В самом ответе имена полные |
| Предложить замену в активной заметке | propose_edit, dismiss_proposal для отмены с token и path | proposal с source, current и canDismiss. Принятие вручную, затем save_states. Отмена сравнения из буфера только вручную |
| Изменить открытый черновик ежедневных заметок, шаблонов, уникальной или случайной заметки, компоновщика | preferences_control с page, затем stageJournal, resolveJournal, resetJournal или saveJournal | preferences → journalForm с saved, draft, conflicts и новым token |
| Проверить возможные копии после сбоя сохранения | В списке черновиков recovery_control с replacementFolder и index, затем revealReplacement с тем же index и свежим token | recovery → replacementFolders с pending, skipped, count, index и относительным folder. Содержимое проверяется вручную |
| Просмотреть совпадения PDF и перейти к конкретному фрагменту | pdf с part=results, затем pdf_navigate с showHits, selectHit или hideHits | pdf.search для текущего index, resultsOpen и resultsOffset. Новый token получать через part=results |
| Добавить закладки из JSON | preferences_control с openReview и kind=bookmarks, затем selectReviewRow или selectReviewAll и applyReview с reviewed=true | preferences с list=review и kind=bookmarks, проверить selected, partial, issue на всех страницах и обновить token |
| Проверить URI | uri_control | uri_review |
| Выбрать строку | filter, picker_select, choose, dismiss | picker с актуальным токеном |
| Проверить шаблон | preview_template, template_back, confirm_template | picker, editor, save_states |
| Управлять раскладками | layout_control | layouts |
| Проверить вырезку | clip_control | clip, clip_rules |
| Выполнить встроенную команду | execute по ID из commands | state, commands, status |
| Переназначить клавиши | preview_shortcuts, import_shortcuts, set_shortcut | shortcuts, commands.importIds |
| Открыть настройки и сменить страницу | preferences_control | preferences, state.workspaceDefaultsOnError, state.layoutWarning |
| Изменить положение панелей | panel_control | panels, включая centerWidth |
| Найти причину блокировки панели отдельного редактора | panels с view любой вкладки окна | dialogs с kind, read и pending, composing, dragging, jumpBusy. При mainDialogBlocked читать state без view. Для чтения формы нужен view выбранной вкладки |
| Узнать команды контекстного меню Markdown | editor с view и offset=0, editor_command с token | editor.menu, activationMenu для связанного редактора, повторное чтение editor и save_states |
| Открыть «Ещё действия» главной вкладки | execute с id=menu при state.tabMenuOpen=false | tab_menu с view, token и items в порядке интерфейса |
| Нажать пункт открытого меню | execute с id из items при canExecute=true, tabMenuToken и при наличии expectedAction | state.tabMenuOpen, views и результат соответствующей команды |
| Перенести через пункт «В окно» | tab_menu_move с window из items и token | views, save_states, windowPending |
| Показать файл и скопировать ссылку с вкладки | reveal_view, copy_view по copyFormats из views | tree, copied и format |
| Закрепить или закрыть вкладки | pin_view, close_view, close_neighbors | views, closed_tabs, save_states |
| Свернуть или раскрыть ветку папки | tree_control с collapseBranch или expandBranch и путём с / в конце | tree, collapsed, pending, cursor. В отдельном окне указывать view |
| Открыть документ из дерева | tree_control с open, openDuplicate, openDown, openRight или window | tree с canOpenDuplicate, canSplit и canOpenWindow, затем views |
| Создать объект или найти в папке | tree_control с create, quickFolder или searchFolder | tree.createKinds, quick, picker, search |
| Подготовить ссылки для выбранных файлов | tree_copy_preview с path или selection=true | text, count, nextOffset и copyToken. Для absolute возвращается redacted |
| Скопировать проверенный текст | tree_control с copy и теми же token, copyToken, format и выбором | state=copied и count |
| Перенести вкладку | move_view, group_control | views, groups, tab_strip |
| Переключить чтение | set_mode | views, reading_selection, editor |
| Прокрутить редактор без смены выделения | go_to_line с token, view, viewportOnly=true, position строкой с номером от единицы, fraction от 0 до 9999 | editor и reading_selection отдают viewport.sourceTop после отрисовки |
| Разобрать конфликт | conflict_control | conflicts, save_states. В сравнении draftVerifiedAtOpen относится к моменту открытия, null означает отсутствие проверки |
| Проверить сохранность одного черновика | save_states с verifyOwner из поля owner и token предыдущего списка, без параметров страниц | verification.result. Значение current подтверждает совпадение опубликованной записи с подтверждённым вводом. Не включает кандидаты IME. Подробности в MCP.md |
| Сверить снимки и корзину | recovery_control | recovery |
| Переименовать | rename_control | rename, tree, views |
| Найти и открыть результат | search_control | search, views |
| Открыть проверенный URL из Bases | base_navigate или base_embed_control с linkAction=follow, точными linkPath и linkFragment, reviewedWeb=true, paneType=tab/right/down/window | views и web с windowPending, detached, failed и message |
| Развернуть выбранную группу из меню списка вкладок | groups, затем group_control с operation=maximize, group от 1 и token | groups.active, maximized и views.mainGroups[].visible. Для возврата operation=restore |
| Разделить вкладку сайта или видео без загрузки | page_session с view, затем тот же view, token, target, reviewed=true и operation=splitRight или splitDown при page.canSplit | groups и views, затем page_session копии. Проверить suspended и remembered |
| Переместить веб-страницу, видео или вернуть окно медиа | view_menu с view из views, затем указанный в moves инструмент move_page или window_move | views с актуальными pageGroup, window и windowPending. Для окна аудио и картинки предлагается dock |
| Изменить восстановление страницы или видео | view_menu.pageActions показывает операции. В page_session прочитать и сверить target, передать его, token, operation и reviewed=true | page_session и views. Загрузка может обратиться к сети. remember сохраняет адрес в раскладке открытым текстом. duplicate создаёт приостановленную копию |
| Прочитать меню вкладки графа главного окна | view_menu.graphMenu содержит window. Передать его в graph с part=tabMenu | items с подписью и полями control для graph_control. Добавить тот же window и token. Для соседних вкладок использовать close_neighbors |
| Добавить или изменить закладку глобального графа | graph_control с operation=bookmarkTab, window и token из graph. Пункт появляется при допустимом состоянии графа и включённых закладках | bookmarks показывает открытый редактор. Далее bookmark_control со свежим токеном. При отмене закладка не меняется |
| Перестроить граф | graph_control | graph |
| Выбрать узел холста | canvas_navigate | canvas |
| Подготовить правку холста | canvas_plan | document_review, canvas |
| Изменить отображение столбца таблицы | base_navigate с formatColumn и cellFormat или base_embed_control с operation=formatColumn, column и cellFormat | base или base_embeds с cellFormats, tableHeader.visibleColumns[].cellFormat и displayOverrides в строках |
| Сбросить форматы столбцов и разделитель в текущем представлении | base_navigate с resetDisplay=true или base_embed_control с operation=resetDisplay | base или base_embeds с customDisplay=false, csvSeparator=comma и новым token |
| Сменить разделитель CSV | base_navigate с csvSeparator=comma или semicolon, для блока base_embed_control с operation=csvComma или csvSemicolon | base или base_embeds с csvSeparator и новым token |
| Получить CSV без записи | base или base_embeds с section=csv, csvSelection или csvResults | separator, snapshot, text, nextOffset, sha256 |
| Сохранить CSV | base_navigate или base_embed_control, exportCsv для таблицы, rangeAction=exportCsv для выделения или exportResultsCsv для поиска | csvExport с separator, busy, saved, cancelled и error. Путь выбирает пользователь |
| Переключить вид базы | base_navigate | base |
| Подготовить правку базы | base_plan | document_review, base |
| Просмотреть формульные подсказки | base с section=suggestions | items, nextOffset |
| Навигация PDF, масштаб, поиск, аннотации и выделение | pdf_navigate, execute для доступных команд | pdf.commands, commands, pdf_text |
| Буфер PDF | pdf_navigate с copyClipboard, overwriteClipboard=true, путём, страницей, форматом и токеном | pdf.commands[].clipboardFormat → pdf_text, без записи через execute или choose |
| Изменить закладки | bookmark_control | bookmarks |
| Предпросмотр шаблона и подтверждение | preview_template, confirm_template | editor, save_states |
| Сохранить и изменить фрагменты CSS | preview_css_colors, apply_css_colors с operation=snippets и snippetNames либо snippetIndex, snippetRevision и snippetAction | css_colors.snippets, discardsSnippets, token предпросмотра |
| Изменить палитру CSS | preview_css_colors, apply_css_colors с source, sources по порядку или transferToken | css_colors.import, orderedSourceSha256 для списка, token предпросмотра |
| Просмотреть возможности пакетов | extensions с operation=list | capabilities, storeUrl |
| Изменить декларативный пакет | extensions, extension_control | extensions |
| Панель пакета и журнал | follow_shortcut для команды view, extension_control с detachView, dockView, closeView или clearActivity | palette, extensions с operation=view и свежим token |
| Прочитать контекстное меню тега | tags с section=menu, index и token. В подменю раскрыть items | control для tags_control с теми же token и view. После поиска читать search, после закладки bookmarks, после сворачивания tags |
| Просмотреть копирование тега или поиска без изменения буфера | tags с section=copyPreview, index, format, exact и token | preview.text и copyToken. Для копирования передать оба токена в tags_control с operation=copy и прежними параметрами |
| Прочитать меню сноски или упоминания | references с panel=footnotes, part=menu, token, index и при необходимости occurrence | control для reference_control с path, token и тем же view. После перехода читать editor и views |
| Прочитать меню исходящей ссылки | references с panel=outgoing, part=menu, token и index. Для упоминания сначала раскрыть details и передать видимый occurrence | При requiresTarget прочитать part=target, проверить адрес и добавить target к control. После reference_control сверить views и references |
| Предпросмотр отключения Canvas и Bases | settings, preview_core_plugins, preferences, layouts с pending=true | coreModule.onDisable, filesToClose, blocked, kind=canvas/base/embeddedBase |
| Проверить последствия выключения веб-просмотра | settings, preview_core_plugins, preferences | coreModule.onDisable, webPagesToClose, videos, views |
| Найти команды модуля и причину недоступности | settings, shortcuts, preferences, filterHotkeys | coreModule.shortcutFilter, category disabled, module, moduleDisabled, commandCount |
| Возврат занятых стандартных сочетаний | desktop_set_shortcut с resetTransfer или desktop_preferences_control с reviewReset и confirmReset | resetReview.owners, canReassign, resetToken, reviewed, hotkeyReset |
| Предпросмотр горячих клавиш, сопоставление неизвестной команды | preview_shortcuts и import_shortcuts с mappings, в настройках mapHotkey | shortcuts.importIds, canMap, manual, unmappedKeys, conflicts |
| Сверить две локальные папки | pair_control | pair, changedSides, plan.hiddenDeletions |
| Открыть WebDAV, Git, S3 или CheKak Sync, листать результат | pair_control · webdav, git, s3, hosted, previousPage, nextPage, back | pair · transport, commit для Git, contentEncrypted, readOnly, inventory.compared, comparison. pending, marked, preserveAs, manualTransfer, moveTo, canRestore, canRemove, operation, progress, requiresPreview, moveLinks, eligibleNotes и eligible. Адрес, авторизация, выбор и подтверждение передачи доступны только вручную |
| Экспортировать текущую заметку из меню заголовка | note_path_control, exportNote | publish, note, edition.printable, actions |
| Выбрать параметры PDF и открыть диалог сохранения Windows | publish_control, pdfPaper, pdfLandscape, pdfMarginMm, pdfScalePercent, pdfBackgrounds, pdfReset, savePdfDialog | publish, edition.pdf, busy, error. Файл выбирает пользователь. Ответ dispatched не подтверждает запись |
| Подготовить HTML и открыть форму HTTPS | publish_control, publishDialog | publish, output, networkPublish, edition.serverState |
| Узнать адрес Store без открытия | commands с filter=id:store | externalUrl |

## Открытые области

Для каждой строки сопоставить доступность из главного окна, группы и отдельного окна. Указать, какие действия требуют отдельного разрешения записи. Проверить отмену диалогов, повторный запрос после смены вкладки, устаревшие токены и действия контекстных меню. Нативный выбор пути и открытие внешней ссылки требуют отдельной оценки результата. Текст ответа о запуске команды сам по себе не подтверждает завершение.


Win09 · desktop_rename публикует nameMatchCount и строки nameMatch с name, path, before, after и summaryPage. Сопоставить со страницами «Совпадения имён» при появлении третьего дубликата, переносе папки и повторном построении плана на Win19.


Win10 · Для desktop_graph сопоставить lastIndex.excluded со счётчиком исключённых заметок и холстов, lastIndex.failed со skippedFiles. При изменении правил отдельно проверить кэш и порядок выдачи узлов в основном и отдельном окнах на Win19.


Win11 · После переноса Canvas дождаться загрузки и окончания локального поиска, заново прочитать состояние desktop_canvas_find. Сопоставить область, регистр, целое слово, список и текущее совпадение. Убедиться на Win19, что токен поля из прежнего окна отклоняется.


Win12 · desktop_base_embeds поддерживает section=suggestions по row и token, включая блоки кода без собственного файла. Сопоставить результаты с desktop_base и проверить привязку страниц к блоку на Win19.


Win13 · В desktop_picker сравнить порядок, matchField, matchKind и ranges для шаблонов в основном и отдельном окнах. Для второй страницы обязателен актуальный token. Проверить на Win19.


Win03 и Win04 · При восстановлении из корзины сопоставить путь открытой заметки с lastWrite.path и отдельно проверить lastWrite.trashRecordRemoved. При false сверить предупреждение в панели с результатом обновления списка. При замене заметки между сохранением и очисткой сверить состояние конфликта и ревизию черновика в desktop_save_states с диском на синтетике.


Win06 · Фактическое положение окон доступно в desktop_views.windowStates по ключу window. Для основной области используйте main. После смены экрана дождитесь windowPending=false, перечитайте windowStates и сравните active, visible, scaleFactor, screen, restoreSize, restoreOffset и maximized с раскладкой. Для фоновых окон в предпросмотре windowPlacement указано requestActivationOnRestore=false.


Win14 · В окне вырезки desktop_clip сообщает page с нуля, pages и pageOffset первого элемента страницы. desktop_clip_control с operation=showPage, index и token переключает видимую страницу. Для чтения результата запросить desktop_clip заново и использовать pageOffset как offset. Выбор шаблона по-прежнему принимает индекс строки во всём списке.


Win14 · Контекстное меню заголовка доступно в desktop_outline с format=menu, line от единицы, свежим token и тем же view. У пунктов подменю уровня поле checked отмечает текущий уровень. Для desktop_outline_control дополните control полями path, token, view и при requiresTitle=true полем title. После bookmarkHeading прочитайте desktop_bookmarks и используйте desktop_bookmark_control. Изменения закладок требуют подтверждения в форме.


Win03 · Для связанной вкладки после закрытия исходной используйте owner с sourceClosed=true из desktop_save_states. При externalPending дождитесь обработки и получите новый token. Запросите verifyOwner, token и verifyDisk=true без пагинации. Сопоставьте verification.disk.status с baseRevision, matchesBuffer и состоянием сравнения.


Win03 · «Вернуть редактор и сравнить» из предупреждения или меню связанной вкладки соответствует desktop_conflict_control с operation=recoverLinked, path и token из desktop_conflicts. Для привязки к конкретному виду передайте также view. В desktop_save_states прежний owner должен получить sourceClosed=false. Проверьте draftVerifiedAtOpen в сравнении, затем копию либо перепривязку к найденному файлу.


Win04 · «Сохранить копию в корне» доступно в сравнении при copyInRoot=true. Передайте desktop_conflict_control с operation=keepBoth, path и свежим token. Проверьте desktop_views, desktop_save_states и notice в desktop_conflicts, если сравнение осталось открытым.


### Win09 · Неоднозначные вложения

В desktop_rename на страницах summaryPage записи nameMatch включают fileKind (note, attachment, canvas или base), path, before и after. Общее число записей даёт nameMatchCount. В documentLink флаг ambiguous означает неоднозначность. Внутри link поля alternative_before и alternative_after показывают по одному кандидату при неоднозначности соответствующей фазы. Все затронутые совпадения смотрите в nameMatch. Документы Canvas и Bases требуют ручного разбора. Проверка на Windows запланирована в Win19.


### История перенесённых документов

Записи истории Canvas и Bases содержат originPath рядом с snapshotId и label. Это путь внутри хранилища на момент создания снимка. Для сравнения и восстановления передавайте текущий путь документа и идентификатор снимка. При изменении журнала или повторном использовании старого имени перечитайте список с нулевого смещения. Поле originPath доступно и в строках открытой панели истории Canvas.


### desktop_suggestions · Полнота поиска

В готовом результате complete показывает, полностью ли просмотрены цели без усечения. skipped считает уникальные неполностью проверенные цели, incompleteHeaders — сколько из них имеют непрочитанный заголовок, firstIncompletePath — первый такой проблемный путь среди всех целей либо null. При complete=false групповая замена недоступна. После устранения проблемы обновите список и получите новый token.


Win12. Для section=suggestions в desktop_base и desktop_base_embeds передавайте formulaName для исключения прямых и косвенных обратных ссылок. Это относится также к созданию формулы, если выражения уже ссылаются на её имя. Используйте границы start и end из ответа в байтах UTF-8. Например, для свойства length замена может включать точку перед именем. Позиция cursor относится к тексту после замены.


Win13/14 · Поиск в PDF. В desktop_pdf поле search содержит expanded, caseSensitive, wholeWords, diacritics, highlightAll и optionsToken. В desktop_pdf_navigate укажите operation=setSearchOptions, path, token из search.optionsToken и хотя бы один из пяти логических параметров. Отсутствующие параметры и запрос сохраняются. После изменения условий дождитесь search.pending=false и заново прочитайте состояние. Команды pdf-search-options, pdf-match-case, pdf-whole-words, pdf-diacritics и pdf-highlight-all переключают соответствующие флаги.


Win05/07. Команда toggle-ribbon меняет видимость ленты с проверкой expectedAction по nextAction (showRibbon или hideRibbon). В desktop_ribbon_control операции showRibbon и hideRibbon принимают token из desktop_ribbon без id. Они меняют настройку оформления и видимость в текущей раскладке. Операции show и hide по-прежнему управляют отдельными кнопками. Команда focus-ribbon переводит фокус на доступную кнопку без её запуска. Из документа первой будет кнопка с entryId. Для заданной кнопки используйте focus с id. После отрисовки сверяйте shown, focusedId и position в desktop_ribbon.

В desktop_panels для основного окна left.focusWithin показывает фокус в области навигации, right.focusWithin в основной панели инспектора, right.companionFocusWithin в дополнительной панели под навигацией. Названия сторон логические, учитывайте перестановку панелей и right.docked.


### Корзина заметок

В предпросмотре desktop_recovery при доступной исходной папке restoreAsCopy=true означает, что восстановление создаст нумерованную копию даже при последующем освобождении имени. При false повторная проверка перед записью всё равно может потребовать копию. Состояние входит в token. Для явно заданного пути canCopyAs отражает предварительную проверку формы и индекса. Диск и черновики проверяются при записи. Явно выбранное имя автоматически не меняется.


### Ссылки из выдачи

Для форматов вики и Markdown при неоднозначном или отсутствующем адресе copyText равен null для всей запрошенной страницы. Поле path остаётся доступным. Для проверки конкретной строки можно запросить limit=1. При копировании всей выдачи проверяются также пути за пределами страницы. Если хотя бы одна ссылка небезопасна, команда оставляет буфер без изменений. Для URI файлов доступны заметки, Canvas, Bases, PDF и проиндексированные изображения, аудио и видео.


| Действие | Инструмент | Проверка |
|---|---|---|
| Перенести исключения из переданного app.json | desktop_preview_editor_settings и desktop_import_editor_settings с userIgnoreFilters в only либо просмотр editor в настройках | desktop_search_exclusions → saved |
| Настройки → Исключённые файлы и папки → Проверить путь | desktop_search_exclusions с rules и path | excluded и matchingRules |
| Заменить или очистить исключения | desktop_set_search_exclusions с rules, token и reviewed | Повторно запросить saved и сверить desktop_search и desktop_graph |


### Смена исключений в открытых окнах

desktop_quick возвращает excluded для ранжированных результатов. true означает, что правило поиска понизило приоритет файла. В mainStart для списка недавних без ранжирования возвращается null. После изменения правил заново запросите desktop_quick и desktop_search для нужного view и дождитесь завершения загрузки. У desktop_graph получите новый token при ready=true для каждого окна.


### Диктофон

desktop_recorder возвращает общее состояние записи для всех окон без открытия устройства. Возможные phase — idle, recording, paused, pending и saving. seconds считает принятый звук в целых секундах. Когда отсчёт недоступен, поле равно null. origin содержит исходный путь при наличии привязки. Звуковые данные не выдаются.

Проверяйте canPause и canResume вместе с desktop_commands для выбранного окна. Через desktop_execute доступны record-pause и record-resume. После команды перечитайте phase. При pending фрагмент ожидает решения пользователя. record-stop может создать вложение и вставить ссылку в выбранную заметку, record-cancel удаляет фрагмент. Команды воспроизведения независимы от паузы записи.


### Просмотр публикации

desktop_publish в режиме просмотра сайта возвращает в edition поля htmlBlake3, htmlChanged и previousOutput. Поле previousOutput принимает local для последнего локального экспорта сайта и upload для подтверждённой отправки. При отсутствии сохранённого хеша htmlChanged и previousOutput равны null. Для экспорта отдельной заметки все три поля равны null. Перед удалённой публикацией требуется отдельное сравнение с сервером.


### Canvas · действия внутри карточки

В desktop_canvas с actionsFor вложение среди текста сохраняет адрес ссылки. resolvedMedia содержит данные PDF или границы аудио и видео в миллисекундах, resolvedBase содержит path и view. У миниатюры холста действие open с типом canvas. В следующих страницах и фрагментах передавать выданный previewToken. При display.hiddenByBlock режимы modes пусты. Раскрыть соответствующий calloutFold через desktop_canvas_open и заново получить actionsFor с нулевого смещения без старого previewToken. При смене видимой раскладки токены действий пересчитываются.


### Canvas · Вложенная заметка

Для узлов text и file поле excerptCount сообщает число раскрытых фрагментов. При единственном фрагменте embeddedNote в списке узлов и previewFor сообщает его путь. В записи previewFor рядом с text находится массив excerpts. Для каждого фрагмента переданы path, target, truncated, startByte и endByte. Смещения в байтах UTF-8 относятся к полному тексту до сворачивания, правая граница исключена. В результатах поиска и действиях внутри фрагмента embeddedNote сообщает путь источника. Ссылки фрагмента разрешаются относительно этого пути. tasksFor исключает задачи фрагмента. Диапазоны preview не используются для замены в исходнике. После изменения отслеживаемого файла обновить холст и заново получить предпросмотр и действия.


### Canvas · PDF и Bases в смешанных карточках

В записи previewFor поле documents.objects описывает вложения раскрытых блоков. Для PDF возвращаются адрес страницы, область, выделение и размеры при наличии. Запись описывает целевой фрагмент, загрузку изображения она не подтверждает. Для Bases sampleKey указывает на запись documents.samples. Состояние loading сменяется на ready с полем sample либо error с сообщением. При linkOnly доступна ссылка без загруженного представления. В sample доступны путь, ревизия файла базы, название и тип представления, заголовки, показанные значения, общее число строк и столбцов и число пропусков. После изменения данных обновить previewToken. Для открытия использовать соответствующую ссылку из actionsFor.


### desktop_views · Состояние окна Windows

В windowStates[window].native поля foreground и keyboardFocus отражают состояние активного окна Windows и фокуса клавиатуры, включая дочерние элементы управления. minimized и zoomed показывают состояние Win32. Поля screenPx, workPx, framePx и clientPx содержат левую, верхнюю, правую и нижнюю границы в физических пикселях относительно виртуального рабочего стола. Координаты могут быть отрицательными. Для свёрнутого окна framePx и clientPx равны null. Состояние считывается без активации окна и не входит в идентификатор снимка вкладок. После смены дисплея заново получить desktop_views по завершении обработки событий.


### Win07/14 · Сочетания и режимы

В desktop_preview_shortcuts статус aliasConflict означает несколько выбранных исходных имён одной команды. Соседние имена указаны в aliasSources. В only передайте нужные исходные имена, включая прочие выбранные строки. Получите новый token перед desktop_import_shortcuts. Применяются только строки change.

В desktop_commands и desktop_execute доступны toggle-source-mode, read, theme-switch, theme-light, theme-dark, theme-system, follow-link-split и follow-link-window с учётом доступности в выбранном окне. Для меню заметки используйте desktop_note_path_control с операцией toggleSourceMode. Повторно запросите desktop_note_title и сравните livePreview. Значение относится к указанной группе. После перехода по ссылке проверьте целевую группу или окно в desktop_state. Проверка поведения отложена до Win19.


### Win07/08/14 · Режим редактора

desktop_status возвращает в note поля editorDefault (live или source), liveOverride (true, false или null при наследовании) и livePreview (фактический режим при редактировании). Те же поля доступны в desktop_note_title. В desktop_set_mode повторите view и передайте актуальный note.modeToken. Чтение сохраняет выбранный режим правки. Переключение через toggle-source-mode или toggleSourceMode действует в выбранной группе. Связанные вкладки только для чтения следуют режиму своего редактора. Команда default-editor-mode либо операция defaultEditorMode в desktop_note_path_control возвращает наследование. Настройка livePreview в параметрах хранилища определяет режим по умолчанию.


### Win06/08/14 · Режим и позиция в группе

Для изменения фоновой группы повторите view из desktop_views в desktop_status и desktop_set_mode. Перечитайте обе группы после обмена фокусом. В сохранённой раскладке documentTab и noteState возвращают liveOverride. Второе число scrollAnchor — доля в десятитысячных от высоты строки на экране. При blockScroll=true доля относится ко всей строке исходника с переносами и зарезервированной областью вложения. Для закрытых вкладок аналогичные данные находятся в position.editorAnchorByte, editorAnchorFraction и blockScroll.


### Win03/04/14 · История и ревизии

Для панели history в desktop_recovery списки версий, даты и предварительный просмотр очистки возвращают revision. Это сохранённая ревизия открытой заметки. После её смены повторно прочитайте панель перед выбором индекса или применением плана. В главном окне canPreviewExpiry и canApply учитывают конфликт, ввод IME и незавершённое автосохранение этой заметки.


При опросе результата компоновки и её отмены по resultToken ответ phase=applied может содержать warning. В этом случае операция с файлами завершена. Перед следующей записью проверить desktop_save_states для обеих сторон и разрешить конфликты редакторов. Повторно применять ту же операцию не требуется.


### Canvas · Вложения в ячейках

Для desktop_canvas previewFor поле documents.objects[].slot обозначает номер документа в блоке. Для объекта в таблице column указывает столбец. В excerpts поля tableBlock и column указывают строку предпросмотра и столбец. beforeSlot показывает, сколько документов строки предшествуют фрагменту. Нумерация с нуля. Для каждого фрагмента дополнительно доступен display с inPreview, startByte, endByte и hiddenByBlock. Эти смещения относятся к text после сворачивания, верхние startByte и endByte остаются в полном тексте. Для скрытого целиком фрагмента видимых смещений нет. В actionsFor объект display указывает tableBlock и column для ссылки в ячейке или внутри фрагмента этой ячейки. Внутри вложенной таблицы указана ближайшая ячейка. После сворачивания обновить previewToken и список действий.


### Canvas · Цепочки вложений

В desktop_canvas previewFor массив excerpts упорядочен по позиции в полном тексте, родитель предшествует вложениям. depth начинается с единицы. Для вложенных фрагментов parentStartByte указывает startByte родителя. Диапазон родителя включает текст дочерних фрагментов. Для поиска и actionsFor поля embeddedNote, embedDepth и embedStartByte указывают ближайший фрагмент, содержащий совпадение или действие. Повторные включения различаются позицией. Для навигации по свёрнутому тексту используйте display и актуальный previewToken.


### Canvas · Строки Bases

В desktop_canvas previewFor у готового образца в documents.samples доступны sampleId, rowPaths, covers, widths, groupLabel и groupStarts. Позиции rowPaths и covers соответствуют rows. В groupStarts для первой видимой строки группы указан массив из подписи и общего количества строк группы. Остальные элементы равны null. Для перехода к файлу выберите в actionsFor действие с baseRow по block, slot, sampleId и row. Индексы начинаются с нуля. В desktop_canvas_open передайте index и token этого действия, путь и ревизию холста, узел и разрешённый mode. Для открытия представления базы используйте исходную ссылку. После пересчёта образца обновите previewToken и действия.


### Canvas · Действия ячеек Bases

У образца в documents.samples поле cellStyles содержит записи по индексам row и column. У обычных текстовых ячеек записи нет. checked передаёт логическое значение или null. icons и html используют байтовые границы UTF-8 по сокращённому значению rows. images и links перечисляют элементы ячейки, moreImages и moreLinks показывают число оставшихся. Для открытия использовать действия из actionsFor с тем же sampleId. Поле baseRow.part принимает значения file, cover, image или link. У image и link имеются column и одноимённый индекс элемента. Все индексы с нуля. Доступность проверять по текущим действиям, поскольку веб-просмотр может быть выключен. Для перехода к представлению целиком использовать ссылку на базу.


### Черновики после запуска

| Действие | desktop_recovery_control | Где прочитать результат |
|---|---|---|
| Открыть или скрыть уведомление | openDraftNotice или dismissDraftNotice с token из desktop_state.draftNotice | desktop_state.draftNotice и при открытии desktop_recovery |
| Показать требующие проверки или все версии | reviewDrafts или allDrafts с token списка | desktop_recovery возвращает reviewOnly, reviewCount, allCount и diskAtScan у записей |
| Перейти к первому отличию | firstDifference с token предпросмотра | desktop_recovery возвращает page, pageStartByte и diskAtPreview |


### Markdown · Контекстные меню таблицы

| Действие | Запрос desktop_table с table | Результат |
|---|---|---|
| Правая кнопка на маркере строки данных | grip=row, gripIndex от 1 | gripMenu.first, last и items |
| Правая кнопка на маркере столбца | grip=column, gripIndex от 0 | В items отмечено общее выравнивание столбцов |
| Добавление снизу или справа | grip=appendRows или appendColumns | В items перечислены допустимые количества с учётом предела в 64 столбца |
| Выполнить пункт | Передать items[].control с token и прежним view в desktop_table_control | Повторно запросить desktop_table, проверить selection и строки данных. Для copy проверить state в ответе команды |


### Win18 · Регистрации текущего пользователя

«Настройки → Обновления → Сверить файлы» соответствует desktop_updates_control с inspectInstall. Дождаться desktop_updates.phase=installReport. Сверить installation.associations.uri, openWith, startMenu и scope с интерфейсом и отчётом ckobs install:check. Для переноса привязок служит отдельный локальный сценарий владельца.


### Дерево · вложения

| Действие | Запрос | Результат |
|---|---|---|
| Создать дубликат | desktop_tree_control с requestAttachmentCopy | desktop_recovery без view, panel=attachment, destination |
| Удалить в архив | desktop_tree_control с requestAttachmentTrash | desktop_recovery без view, revision, bytes и confirm |
| Подтвердить | desktop_recovery_control с confirmAttachmentCopy либо confirmAttachmentTrash, token и path | desktop_recovery с writeId, затем desktop_tree |
| Вернуть удалённый файл | desktop_archive и desktop_archive_control с restoreAttachment | desktop_recovery с writeId, затем desktop_tree |


### Дерево файлов · дублирование папки или нескольких файлов

В desktop_tree найти строку с requestTreeCopy. В desktop_tree_control передать operation=requestTreeCopy, актуальный token и path папки с завершающим слешем либо одного из выделенных файлов. Для отдельного окна указать view. Выделение относится к исходному окну.

Далее в главном окне без view запросить desktop_recovery. Для panel=treeCopy дождаться phase=confirm, прочитать path новой папки без конечного слеша, revision, files, bytes, sourceCount и items. Поле relative задаёт путь внутри копии, пустое значение обозначает корень. Страницы читать по nextOffset с token и offset. Для записи через desktop_recovery_control передать operation=confirmTreeCopy, точный path назначения и token этого просмотра. Для отмены использовать close. Результат читать через desktop_recovery только с writeId из lastWrite.id. При phase=error доступно закрытие без записи.


### Заголовок заметки и быстрый переход

В desktop_note_title массив menu перечисляет пункты контекстного меню в порядке интерфейса. Поля title, operation, available и clipboard обозначают подпись, действие, доступность по текущему состоянию редактора и запись в буфер. Поле unsaved показывает отличие текста редактора от сохранённой заметки. Для группы или отдельного окна указывайте тот же view при чтении и выполнении desktop_note_path_control. Во время ввода, при конфликте или изменении файла на диске действие может быть отклонено. При правке текста получите свежий token.

В desktop_quick_control выберите строку через select с path, затем заново прочитайте desktop_quick. В обоих инструментах чтения linkPreview содержит path и текст ссылок без записи в буфер. copyWiki означает вики-ссылку, copyMarkdown означает Markdown, copyLink использует текущую настройку. Значение null у формата означает, что безопасная однозначная ссылка недоступна. Выбирайте действие из actions для текущей строки. Копирование заменяет буфер обмена, настройка хранилища сохраняется. В быстром переходе для операции укажите точный path и актуальный token.


### Следы незавершённых файловых операций

В desktop_state поле draftNotice.stagingFolders отражает отдельный счётчик временных папок на момент открытия. Даже при attention=0 можно вызвать openDraftNotice с актуальным токеном уведомления. В desktop_recovery дождаться replacementFolders.pending=false. Поле kind принимает replace, trash либо copy. Для replace поле preparedFileName содержит .prepared. Для остальных оно равно null. Имена могут относиться к действующим операциям. contentsVerified=false означает, что приложение не проверяло содержимое. После replacementFolder и чтения нового токена revealReplacement открывает расположение в Проводнике. Автоматического удаления и восстановления нет.


### Восстановление на выбранном экране

В desktop_layouts поле displays содержит доступные экраны, их displayNumber, размер рабочей области в логических пикселях, current, primary и displayIdentity. Значение monitor означает привязку к интерфейсу монитора Windows, platform означает запасной идентификатор GPUI. В desktop_views это поле доступно в windowStates. Исходный системный путь интерфейса не передаётся.

Для сохранённой раскладки используйте name и windowPlacements=true. Для каждого отдельного окна displayTargets содержит прогноз размеров и смещения на доступных экранах. У displayMatch возможны monitor, platform, legacy для совпадения со старым идентификатором, unavailable либо null при автоматическом выборе. Числа displayNumber действуют для текущего списка дисплеев приложения.

В desktop_layout_control с operation=load передайте name, reviewed=true, свежий token и displayNumber. Не объединяйте displayNumber с onCurrentDisplay. При изменении состава или параметров экранов перечитайте desktop_layouts. Дождитесь окончания windowsPending, сопоставьте desktop_views с прогнозом. Основное окно остаётся на месте. Сохранённая раскладка не меняется. При CK_SECOND=1 основной монитор исключён из списка назначения.


### Верхняя строка заметки

desktop_status возвращает note.viewport для редактора и чтения. Для фоновой группы и отдельного окна передайте view выбранной заметки из desktop_views. Если геометрия ещё не готова, версия страницы устарела или активен ввод IME, возможно значение null. После смены режима перечитайте состояние после отрисовки.

Поле scrollY указывает смещение от начала в логических пикселях. byte отсчитывается с нуля в текущем буфере UTF-8. line, column и columnUtf16 отсчитываются с единицы. В unit=text fraction выражает долю скрытой части перенесённой строки в десятитысячных. В unit=block она относится к исходному блоку с учётом места под вложения. Для чтения вложенной заметки байт указывает на встраивание в родительской заметке. Для переходов между режимами сравнивайте позицию в исходнике, высота представлений может отличаться.


### Vim в основном и отдельном окне

Включить vimMode, выбрать редактируемую заметку и получить token через desktop_editor. В desktop_vim передать тот же view, token и одну команду в command. Для перехода к парной скобке используйте %, для перехода к середине исходника 50%. Чтобы выделить содержимое скобок, выполните v, перечитайте desktop_editor и выполните i[ с новым token. Для замены названия в вики-ссылке используйте ci[. Если получен confirm, проверьте before, after и offset, затем повторите исходный запрос с confirm. После входа в INSERT используется desktop_edit. Команда Esc возвращает обычный режим. См. [клавиши Vim](VIM.md).


### Восстановление в другую папку

В главной панели trash после inspect прочитайте desktop_recovery. Для сохранения в другом месте передайте desktop_recovery_control с operation=setDestination, исходным path и destination вида Архив/План.md. Снова прочитайте desktop_recovery. Используйте свежий token и те же path и destination. Для сохранения исходной записи выберите copyAs при canCopyAs. Для восстановления с удалением записи после сверки файла выберите restoreAs при canRestoreAs и передайте removeFromTrash=true. Поле restoreAsCopy относится только к автоматическому выбору имени при обычном restore. У явно заданного пути нет автоматической замены имени.

Опросите desktop_recovery с writeId из lastWrite.id, даже если панель закрылась. При saved и trashRecordRemoved=false файл уже создан, очистка не подтверждена. Повторять запись не нужно.


### Восстановление файлов в настройках

Действию «Сохранить копию как…» на странице сохранённых версий соответствует desktop_archive_control с operation=restoreCopyAs. Выберите preview через desktop_archive, просмотрите содержимое или размер и хеш вложения. Передайте token, path, index, reviewed=true и точный destination в существующей папке с тем же расширением. Для проверки используйте desktop_recovery с writeId и сопоставьте lastWrite.path с destination. Операция сохраняет исходную запись для заметок и вложений. Для удаления записи корзины заметок после восстановления используется отдельное действие restoreAs в панели trash.


### Обновление индекса

В desktop_state поле indexEvents относится к открытому хранилищу Windows. При отсутствии наблюдателя значение null. Поле mode показывает starting при запуске, subscribed при активной подписке и polling при работе только с периодическим обходом. Счётчик batches показывает число обработанных групп уведомлений об изменении уже известных заметок и холстов. Счётчик resets показывает запросы полного сброса при потере событий, переполнении или структурных изменениях известных папок. Имена файлов, тексты и абсолютный путь в эти поля не входят.

Изменение счётчика означает, что клиент принял уведомление к обработке. Для подтверждения результата сверяйте саму выдачу поиска и данные графа после завершения фонового обновления. При открытии другого хранилища начинается новый отсчёт.


Win03/11/12 · В загруженном desktop_canvas поле checkingSources показывает фоновую сверку JSON и зависимостей, cardsQueued означает запрос на следующее обновление карточек, baseRowsPending отмечает сверку или очередь таблиц внутри холста. Дождаться снятия этих признаков, проверить externalChange и повторно прочитать карточки и таблицы. Ревизия JSON может остаться прежней при изменении Markdown. Для отдельной и встроенной Bases учитывать rowsPending и checking. Счётчик desktop_state.indexEvents.batches означает получение событий, а не окончание обработки.


В desktop_canvas использовать cardsPending для ожидания принудительного обновления от постановки в очередь до приёма нового результата. В этот период запросы текста карточки, кода, фигур, задач, действий и страниц поиска могут вернуть ошибку обновления. Перечитать состояние и получить новые токены с нулевого смещения. Обычная сверка без принудительной загрузки сама по себе не блокирует запросы.


Win03/04 · desktop_state.draftNotice.interrupted показывает, сколько из записей attention обнаружены под временным именем. В списках версий desktop_recovery и desktop_archive, истории редактора, истории отдельного окна и JSON команды ckobs history поле interrupted указывает на такую запись. Вид версии остаётся draft. Для восстановления перечитать предпросмотр по актуальному токену и сохранить копию. Одинаковое содержимое двух записей возможно при прерывании обновления. Удалять их автоматически нельзя.


### Win07/08/14 · Частичные назначения и вставка в Markdown

В desktop_preview_shortcuts поле acceptedKeys содержит распознанные уникальные сочетания до проверки владельцев. При partial=true есть и отклонённые элементы с индексами в problems. По умолчанию такая строка не выбрана. Включите её sourceId в only вместе с остальными нужными строками и получите новый token. Проверяйте status, conflicts и after. Даже в replace к прежним сочетаниям можно только добавить допустимые. Если все элементы отклонены, назначение не снимается. Пустой исходный массив по-прежнему может снять назначение в replace. Списки длиннее 16 элементов пропускаются целиком. В настройках для partial нужен selectReviewRow. Выбор всех сохраняет ручные отметки таких строк, снятие всех сбрасывает их. Для aliasConflict через selectReviewRow снимите лишние варианты.

| Действие | ID для desktop_execute | Чтение результата |
|---|---|---|
| Вставить вики-ссылку | insert-wikilink | desktop_editor |
| Встроить заметку или файл | insert-embed | desktop_editor |
| Вставить тег | insert-tag | desktop_editor |
| Переключить орфографию | toggle-spellcheck | desktop_settings, spellcheck |
| Сменить режим открытия | toggle-default-view | desktop_settings, defaultView |

При работе с выделениями используйте desktop_editor_command с ID из меню и актуальным токеном нужного вида. Для неактивной группы проверьте activationMenu. Команды вставки изменяют текст одним действием. Встроенный адрес вводится между скобками, имя тега после решётки. При выделении допустимого текста его направление сохраняется.


### Win09/14 · Прикрепить файлы

Получить desktop_editor для нужного окна. Для команды attach-file передать в desktop_editor_command актуальные view, token и id. Необязательный массив attachments принимает от 1 до 32 точных путей поддерживаемых медиа из индекса открытого хранилища. Без массива откроется системный выбор файлов. Команда desktop_execute с id attach-file также открывает диалог. Произвольные внешние пути через MCP не принимаются.

Сверить sequence и дождаться выхода desktop_editor.picturePaste.state из pending. Возможны inserted, cancelled и failed. При успехе paths содержит пути в порядке вставки, path — первый путь. Проверить warning, error и фактический текст редактора. Предупреждение о черновике не означает, что требуется повторная вставка. При отмене после изменения выделения запросить свежий token. Ctrl+Z в редакторе отменяет вставку ссылок, файлы остаются.


### Win06/08/12/14 · Незавершённая правка встроенной базы

Перед desktop_set_mode прочитайте desktop_status с view из desktop_views. Если note.embeddedBasePending=true, есть правка во встроенной базе текущей заметки или связанного редактора, для которого меняется режим. У обычных соседних групп свой режим. При блокировке modeToken равен null. Для поиска владельца откройте desktop_layouts с pending=true, строки embeddedBase. Завершите или отмените форму и заново получите состояние. После переноса убедитесь, что сменились только ожидаемые вкладки.


### Win10/14 · Поиск с контекстом

В панели поиска и в поле фильтра графа доступны операторы precededBy, notPrecededBy, followedBy и notFollowedBy. Для desktop_search_control передайте insertOperator с operator и свежим token. Выделение используется как буквальный текст совпадения. Оператор экранирует специальные символы и выделяет заполнитель prefix или suffix. Без выделения сначала замените word. В графе используйте вставку оператора в выбранный фильтр, чтобы передать запрос с нужной группировкой. После вставки перечитайте поле, выделение и токен.

Запрос /(?<=проект )план(?= на неделю)/ находит «план» внутри «проект план на неделю». Для file:/отчёт(?!-черновик)/ совпадением служит «отчёт» без следующего за ним суффикса «-черновик». Проверки контекста не входят в подсвеченный диапазон. Синтаксис и ограничения описаны в KNOWN-ISSUES.md.


Win03 · После удаления или отказа чтения сверить desktop_save_states с verifyOwner, token и verifyDisk=true → verification.disk.confirmedMissing. В открытом сравнении проверить desktop_conflicts → diskStateAtOpen, diskCurrent, localCurrent, canKeepBoth и copyInRoot. При unavailable восстановить доступ, обновить сравнение через desktop_conflict_control refresh и получить новый token.


Win12 · Значок ! во вкладке или в поиске представлений → desktop_base или desktop_base_embeds с section=views и issuesOnly=true → items[].viewIssue. Кнопка «Открыть представление» предлагает первый вид без ошибки структуры в полном списке. Передайте его viewIndex в desktop_base_navigate или desktop_base_embed_control с operation=view. После загрузки сверьте viewIndex и error.


Win11 · В диалоге правки Canvas дополнительные поля JSON листаются кнопками или Shift+PgUp/PgDn. Через MCP запросите desktop_canvas с draftField=extraFields и draft.token. Для перехода передайте desktop_canvas_draft с operation=fieldPage и index. Сверьте draft.extraFields.page и новый token. Перелистывание не записывает холст.


Win16 · Настройки синхронизации → примеры путей до и после переноса → desktop_pair_exclusions с before, after и при необходимости previewFolders и previewFiles. Сверить localStatus у каждого пути и сохранённые folders и files. После desktop_set_pair_exclusions перечитать без параметров preview.


Win17 · Вырезка из Web Clipper → desktop_clip → completedTaskCount и taskCount. Для сверки состояния пунктов и нумерации использовать текст предпросмотра. Поле состояния пункта меняется в браузерном расширении до копирования.


Win15 · Команда «Панель вкладок» из examples/extensions/dashboard.json → desktop_execute по ID из desktop_commands → desktop_extensions с operation=view. Сверить activeView, workspace.layout и activity. Для отделения, возврата, очистки и закрытия использовать desktop_extension_control с актуальным token и reviewed=true.


Win16 · В сетевом режиме pair показывает comparison, restoreDirection и canRestore в inventory. Для конфликта удаления при изменении выбрать восстановление вручную, сверить operation=restore, comparison и restoreDirection на экране confirmation через pair. После подтверждения в приложении перечитать inventory и проверить equal, pending=false.


Win08/14 · Выделить видимый текст форматированного диапазона можно через desktop_reading_selection_control с operation=selectMarkdown, anchor и head в байтах UTF-8 корневой заметки. После этого сверить endpoints, selectedRuns и selectedText через desktop_reading_selection. Для проверки полного перехода режимов сначала выделить Markdown в редакторе и выполнить desktop_set_mode. После возврата сравнить исходный диапазон и направление.


### Win10 / Win14 · Меню найденного файла и совпадения

| Действие | Чтение меню | Вызов и чтение результата |
|---|---|---|
| Контекстное меню строки поиска | desktop_search с section=resultMenu, прежним view, token, path и необязательным абсолютным hit | desktop_search_control с тем же адресом и operation, при копировании добавить part. Проверить desktop_views или lastMatchCopy в desktop_search для проверяемого совпадения. |
| Меню результата запроса в чтении или Live Preview | desktop_query_blocks с section=resultMenu, прежним view, token, row, group, path и необязательным hit на текущей странице | desktop_query_control с тем же адресом и operation, при наличии part либо separate. Проверить desktop_views или lastMatchCopy строки desktop_query_blocks. |

В items разделители помечены separator, вложенные items содержат подменю. Чтение списка не меняет буфер. Для строки файла пропускайте hit целиком. При verifySource цель дополнительно проверяется во время действия. Наличие команды не гарантирует, что в Markdown есть подходящий заголовок или уникальный ^id.


Для обратных ссылок и несвязанных упоминаний запросить desktop_backlinks с part=menu, прежними surface, section, view, panelPath, token, source и при необходимости абсолютным hit без параметров страниц. В desktop_backlink_control передать те же селекторы, path и revision цели, operation пункта и только при наличии его part. Для файла без hit используется open, для совпадения go. Проверить переход в desktop_views и перечитать desktop_backlinks.


### Win06 / Win14 · Создание хранилища

| Действие | Команда | Наблюдение |
|---|---|---|
| Открыть форму | desktop_new_vault_control open | desktop_state dialogs creatingVault и desktop_new_vault open |
| Имя, учебные файлы и фокус | desktop_new_vault_control name, examples, focus с актуальным token | desktop_new_vault name, examples, language, composing |
| Выбрать папку и создать | Локальные действия в основном окне | parentSelected, validDestination, creating, hasError. Смена хранилища завершает доступ к окну из прежнего сеанса. |
| Закрыть форму | desktop_new_vault_control cancel с актуальным token | desktop_new_vault open=false |


Win14 / Win18 · После «Сверить файлы» в настройках обновлений прочитать desktop_updates, installation.localBuild. Для локального комплекта сверить sourceSha256, version, mcpVersion и target с данными упаковки. В таком комплекте installation.candidate пуст. Для версии из коммита сверяется installation.candidate.commit. Поле declaredSigner описывает заявление в комплекте. Отдельно проверяйте подпись издателя.


### Выбор сочетаний внутри команды

В desktop_preview_shortcuts и desktop_import_shortcuts передайте omit как массив объектов с sourceId и chord из acceptedKeys. Для selectable=true можно исключить часть сочетаний, сохранив хотя бы одно. Повторы и отсутствующие ключи отклоняются. omittedKeys перечисляет исключения. additive=true сохраняет прежние назначения при добавлении. Сверьте after и conflicts у всех затронутых строк. Повторите omit без изменений при перелистывании и применении.

В открытых настройках используйте selectReviewKey с kind=hotkeys, row, chord и selected. Выбор сочетания внутри строки не меняет отметку самой команды. Получите свежий token перед следующим действием.


### Разделители, группы и поиск в чтении

В desktop_groups у видимых разделителей есть dividers[].menu. В развёрнутом режиме groupMenu перечисляет группы, selected отмечает текущую. Для available=true передавайте в desktop_group_control token, operation и только присутствующее в пункте поле group или divider. Для balance оба поля пропускаются. Подписи могут содержать данные из заметок.

В режиме чтения desktop_find при pending=false возвращает counterMenu в порядке интерфейса. Передавайте в desktop_find_control path, token, прежний view и operation. Для goTo добавьте matchNumber с нумерацией от единицы. После перехода перечитайте выдачу.
