# Sesja CLI i MCP

## Projekty i historia

Domyślny katalog zależy od [systemu operacyjnego](platforms.md#katalogi-i-ustawienia). Zmienna `XDG_STATE_HOME` przenosi go do `$XDG_STATE_HOME/agent-daw`. Własną sesję wybierzesz przez `AGENT_DAW_HOME` lub `--home KATALOG`. Użyj osobnych katalogów do niezależnych prac. W ramach jednego katalogu wszystkie procesy widzą ostatni aktywny projekt.

```sh
agent-daw project new Midnight --tempo 124 --meter 4/4
agent-daw track add Bass --type midi
agent-daw marker add Intro --at 0
agent-daw project tempo 128 --at 16
agent-daw project meter 3/4 --bar 9
agent-daw project save Midnight/Midnight.cdz
agent-daw project list
agent-daw history
agent-daw undo
agent-daw redo
```

`project new`, `project open PLIK.cdz` i `project restore EPOKA [--at-rev N]` rozpoczynają nową epokę z rewizją 0. Poprzedni projekt zostaje w bazie. Przywracanie tworzy niezapisaną kopię wybranego stanu. Plik `.cdz` jest wymienny z Cadenzą. Historia lokalna i identyfikatory agenta są częścią sesji, a nie tego pliku. Zwykła edycja aktualizuje bazę. Aby przenieść zmiany do pliku, wykonaj `project save`.

Dla ścieżek wewnątrz folderu projektu zapis używa ścieżek względnych. Aby przygotować kopię dla innego komputera, najpierw zapisz projekt we własnym katalogu, wykonaj `project collect --dry-run`, następnie `project collect --factory` i ponownie `project save`. Sprawdź `project missing`. Do powiązania przeniesionych plików służy `project relink KATALOG [--dry-run]`. Binaria CLAP i VST3 wymagają niezależnej instalacji oraz skanu. Użyj `plugin relink`, aby wyświetlić propozycje, i `plugin relink --apply`, aby zaakceptować jednoznaczne dopasowania w jednym kroku. Polecenie `project save --preserve-plugin-state` zapisuje istniejące stany bez uruchamiania wtyczek.

## Transakcje

Każda zatwierdzona edycja przechowuje kompletny stan projektu, identyfikatory, historię i opcjonalne potwierdzenie żądania w jednej transakcji SQLite. Blokada zapisu jest pobierana przed sprawdzeniem rewizji. Odczyty `snapshot`, `diff` i `history` bez klucza żądania mogą obserwować ostatni zatwierdzony stan w trakcie pracy drugiego procesu. Długie nagrania i eksporty zajmują miejsce jedynego piszącego. Czas oczekiwania na blokadę wynosi osiem sekund.

```sh
agent-daw --json snapshot --compact
agent-daw apply --atomic --epoch 1 --rev 4 --request-id "mix-2026-001" \
  --op "gain @t1 -6dB" --op "pan @t1 -0.25" \
  --op "track add Room --type bus" --op "send @t1 @b1 -16dB"
agent-daw diff --since 4
```

Podstaw aktualne numery z odczytu. Operacje wykonują się kolejno bez uruchamiania powłoki. Identyfikator nadany w pierwszym kroku jest dostępny w drugim. Błąd zawiera numer `op` liczony od 1. Cały pakiet daje jeden krok cofania. Pliki wynikowe, nagrywanie, otwieranie projektów i operacje tworzące raporty wykonuj poza pakietem.

Tekst każdej operacji w `--op` oraz `daw_apply` stosuje zasady cytowania POSIX na wszystkich systemach. W PowerShell użyj na przykład `--op "audio import 'C:\Sesje\Mój utwór.wav'"`, aby zachować spacje i ukośniki. W `daw_command` podawaj ścieżkę jako osobny element tablicy `argv`, np. `["audio","import","C:\\Sesje\\Mój utwór.wav"]`.

Po utracie odpowiedzi ponów identyczne żądanie z tym samym `--request-id`, z tego samego katalogu roboczego, w tej samej sesji. Zatwierdzona odpowiedź wróci nawet po zmianie rewizji. Klucze są wspólne dla wszystkich epok w katalogu. Zmienione argumenty wymagają nowego klucza. `undo` i `redo` zwiększają numer rewizji.

SQLite nie obejmuje skutków zewnętrznych. Pliki nagrań, kopie mediów, skany, analizy i eksporty mogą pozostać po przerwaniu procesu. Jeśli program przerwano między publikacją pliku a zatwierdzeniem bazy, sprawdź stan pliku i projektu przed kolejną próbą. Eksport wymaga nowej ścieżki. `project save` na bieżącym pliku zachowuje poprzednią wersję jako `.bak`. Użycie `--force` pozwala zastąpić też inny istniejący plik projektu. Baza, historia i kopie robocze edytora rosną wraz z liczbą zmian. Przed porządkowaniem katalogu wykonaj kopię całej sesji i sprawdź powiązania z nagraniami.

## MCP stdio

Uruchom `agent-daw mcp` jako lokalny proces klienta MCP. Przykładowy wpis konfiguracyjny po podstawieniu własnych ścieżek do programu i do katalogu sesji wygląda tak.

```json
{
  "mcpServers": {
    "agent-daw": {
      "command": "/opt/agent-daw/agent-daw",
      "args": ["--home", "/home/user/Music/session", "mcp"]
    }
  }
}
```

| Narzędzie | Argumenty |
|---|---|
| `daw_help` | `{}` |
| `daw_snapshot` | `{}` |
| `daw_command` | `{"argv":["project","new","Blue","--tempo","100"]}` |
| `daw_apply` | `{"epoch":1,"rev":0,"request_id":"blue-01","operations":["track add Keys --type midi","gain @t1 -4dB"]}` |
| `daw_humanize` | `{"action":"compare","clip":"@c1","profile":"keys","b_profile":"tight","b_seed":7}` |

[`daw_humanize`](humanize.md) przygotowuje wykonania istniejącego klipu MIDI. Aby zatwierdzić wariant B, przekaż obiekt `structuredContent.data.b.apply` jako argumenty kolejnego wywołania tego samego narzędzia. Zawiera ustawienia, zakres, epokę i rewizję z porównania.

W `daw_command` możesz przekazać także `epoch`, `rev` i `request_id` jako pola obiektu. Nie umieszczaj nazwy programu w `argv`. Odczytuj `structuredContent.ok`, `epoch`, `rev` oraz `data` i sprawdzaj `isError`. Katalog sesji ustala się przy starcie serwera. Konto uruchamiające ma dostęp do plików i do wykonywalnego kodu wtyczek. Korzystaj z zaufanych klientów i urządzeń. Izolacja procesu chroni głównie przed awarią wtyczki.

Polecenie `tools` pokazuje dodatkowe narzędzia silnika. `tools NAZWA` opisuje ich schemat. `tool NAZWA JSON` wywołuje narzędzie z oryginalnymi typami Cadenzy, w tym UUID z `tool get_project`. Ten interfejs umożliwia m.in. edycję ekspresji pojedynczych nut, strojenie wokalu, pracę z samplerem i korekcję względem wzorca.

```sh
agent-daw tools set_tempo
agent-daw tool set_tempo '{"bpm":120,"at_beat":16}'
agent-daw tool get_project
```

## Kody wyjścia

| Kod | Znaczenie |
|---|---|
| 0 | Sukces |
| 2 | Błędne argumenty lub błąd operacji |
| 10 | Brak projektu |
| 11 | Nieaktualna epoka, nieznany obiekt lub rewizja |
| 12 | Konflikt rewizji lub ponowne użycie klucza z innymi argumentami |
| 20 | Niedostępny materiał audio, niektóre błędy wejścia lub cisza przy dopasowaniu głośności |
| 21 | Brak urządzenia lub niezgodność pliku wtyczki |
| 22 | Awaria urządzenia |
| 30 | Niekompletny bądź niebezpieczny wynik renderowania lub masteringu |
| 31 | Nieaktualna analiza lub plan |
| 40 | Przekroczony czas oczekiwania |
| 41 | Niepewny wynik lub błąd bazy |
