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

## Czat w edytorze

Panel **F10** działa na dokumencie otwartym w oknie, również przed pierwszym zapisem. Narzędzia korzystają z tej samej sesji co aranżacja i mikser. Gdy pracujesz na kopii roboczej z `agent-daw gui`, standardowe zasady zapisu i scalania z sesją CLI pozostają takie same.

W trakcie pracy agenta możesz obserwować projekt i sterować odtwarzaniem. Edytor tymczasowo blokuje ręczną edycję. Kolorowy obrys wskazuje ostatnio zmienione elementy, np. klip lub suwak w mikserze. Gdy agent dodaje efekt, na ścieżce pojawia się na chwilę jego nazwa.

Niebieski kursor **AI** wskazuje miejsca pracy agenta. Gdy dociera do celu, widać kliknięcie, zmianę i krótkie podświetlenie. Dźwięk i praca agenta nie czekają na animację. Przy szybkiej serii operacji kilka zmian może pojawić się razem. Twoja mysz, zaznaczenie i pozycja widoku pozostają bez zmian.

Czat zajmuje miejsce obok aranżacji i miksera. Tylko w bardzo wąskim oknie wysuwa się nad projektem. **Pin** pozwala zostawić czat otwarty po naciśnięciu **Esc**. Możesz też ukryć czat klawiszem **F10** i śledzić pracę agenta na pasku stanu.

Wiersz operacji pokazuje czynność i jej kontekst, np. **Create track · Celesta**. Kliknij go, żeby zobaczyć parametry, stan i wynik. Dla instrumentu zobaczysz nazwę i preset, dla klipu MIDI podgląd nut, a dla analizy miksu pomiary głośności i rozkład energii w pasmach. **Technical details** rozwija identyfikator narzędzia, argumenty i wynik lub komunikat błędu. Długie wyniki mogą być skrócone. Nazwy operacji są tłumaczone zgodnie z językiem interfejsu.

Przewiń w górę, aby czytać wcześniejsze wiadomości. Wróć na dół, żeby znów śledzić odpowiedź na bieżąco. Panel układa tylko widoczne wpisy i niewielki zapas poza ekranem. Pełna historia bieżącej rozmowy pozostaje w pamięci aplikacji.

Po zakończeniu zadania agent może zaproponować do trzech kolejnych kroków, np. „Sprawdź sybilanty w refrenie”. Propozycje powstają w tej samej odpowiedzi i pojawiają się nad polem wiadomości. Kliknięcie wysyła widoczny tekst jako nowe polecenie i zachowuje szkic. Propozycje należą do rozmowy i znikają po rozpoczęciu następnego zadania. Jeśli agent nie proponuje dalszych działań, panel zostawia więcej miejsca na historię.

### Równoległa praca subagentów

W **F10** możesz poprosić producenta o podział pracy. Na przykład „Uruchom trzech subagentów. Niech równolegle dopracują perkusję, bas i klawisze w refrenie. Każdy ma edytować tylko swoją ścieżkę. Na koniec sprawdź cały miks”. Producent może też sam zaproponować i wykonać taki podział.

Agent DAW uruchamia własne sesje przez narzędzie `run_subagents`. W jednym poleceniu można uruchomić do sześciu subagentów, łącznie z zadaniami przekazanymi dalej. Każdy otrzymuje polecenie użytkownika, swój zakres pracy, bieżący stan projektu i kontekst edytora. Korzysta z tych samych ustawień dostawcy i modelu, narzędzi produkcyjnych oraz uprawnień do plików, wtyczek i odsłuchu. Tryb **Explain** nie pozwala na delegowanie.

Każdy subagent ma własny kolor i podpis przy kursorze. Ten sam kolor znajdziesz przy jego operacjach w czacie. Rozwiń przydzielone zadanie, żeby zobaczyć jego treść, ewentualny plan i wynik. Niebieski kursor **AI** należy do głównego producenta. Kursory wskazują widoczne zmiany i znikają po chwili. Przy wyłączonych animacjach pozostaje kolorowe podświetlenie.

Modele pracują równolegle. Edytor wykonuje operacje na wspólnym projekcie pojedynczo, dlatego najlepiej przydzielać niezależne partie. Producent czeka na wyniki grupy przed kolejnym krokiem. Tylko on może cofać i ponawiać operacje ze wspólnej historii. **Pause** i **Stop** obejmują całą grupę. Po zatrzymaniu lub błędzie wykonane edycje pozostają w projekcie. **Ctrl+Z** cofa cały przebieg, łącznie ze zmianami subagentów. Pliki zapisane na dysku pozostają bez zmian.

Każda sesja zużywa limit konta. W OpenRouter i usługach zgodnych z OpenAI wszyscy dzielą budżet oraz limit odpowiedzi jednego polecenia. Po osiągnięciu budżetu edytor nie rozpoczyna kolejnych zapytań. Odpowiedzi na zapytania wysłane wcześniej mogą jeszcze zwiększyć koszt. W Codexie obowiązują limity konta Codex.

### Model i poziom rozumowania

Pod tekstem wiadomości kliknij nazwę modelu. Wpisz fragment nazwy, wybierz pozycję strzałkami i zatwierdź przez **Enter**. **Esc** zamyka menu. W obu przypadkach wracasz do szkicu. Sam wybór modelu nie wysyła wiadomości. W edytorze **Enter** wysyła polecenie, a **Shift+Enter** dodaje nowy wiersz.

- Gwiazdka obok nazwy dodaje model do ulubionych. Gwiazdka przy wyszukiwarce filtruje listę. W polu wyszukiwania **Ctrl+1** do **Ctrl+9** wybiera kolejne ulubione modele. Na macOS użyj **⌘** zamiast **Ctrl**.
- Codex pobiera listę modeli w osobnym procesie lokalnego CLI przez `model/list`. Przy odświeżaniu listy edytor nie tworzy wątku ani nie przekazuje projektu. W razie problemu możesz odświeżyć katalog lub wpisać identyfikator i wybrać **Use model ID**. OpenRouter udostępnia listę propozycji z aplikacji. Przy własnym serwerze możesz wpisać jego identyfikator modelu.
- Przycisk ze słupkami otwiera suwak rozumowania. Użyj myszy albo strzałek w lewo i w prawo. Dla modelu wybranego z katalogu Codexa dostępne poziomy zależą od danych CLI. Przy **Codex default** wybór modelu zależy od konfiguracji CLI. **Auto** pozostawia poziom rozumowania Codexowi. Okrągła strzałka przywraca ustawienie domyślne.
- Nazwa dostawcy pod polem otwiera pełne ustawienia. Obok sprawdzisz zasady udostępniania nagrań w Codexie lub budżet żądania u pozostałych dostawców.

Po zmianie modelu Codex rozpoczyna nowy wątek przy kolejnym poleceniu. Historia w edytorze i szkic pozostają widoczne. Jeśli kolejna instrukcja zależy od wcześniejszej decyzji, przypomnij ją w wiadomości. Zmiana samego poziomu rozumowania zachowuje wątek. Wyjątkiem jest powrót do **Auto** po użyciu wybranego poziomu, gdy CLI nie podało pierwotnego ustawienia. Edytor uruchamia wtedy nowy wątek, aby przywrócić domyślne zachowanie Codexa.

### Import i wskazywanie materiału

1. W **F10** kliknij ikonę folderu obok **@**. Edytor utworzy `Audio/Imports` i otworzy go w Finderze, Eksploratorze lub systemowym menedżerze plików. Skopiuj tam nagranie. Dla niezapisanego utworu jest to osobny folder tymczasowego projektu. Po pierwszym zapisie możesz zebrać zewnętrzne media w folderze projektu.
2. Wpisz `@` i część nazwy. Wybierz pozycję myszą albo strzałkami i **Enter** lub **Tab**. **Esc** zamyka listę. Jeśli plik dopiero się pojawił, użyj **Refresh**. W jednej wiadomości możesz wskazać pliki, ścieżki, klipy, sekcje i kanał master. Lista podpowiada też pliki referencyjne znajdujące się w projekcie.
3. Napisz np. „Dodaj @Lead Vocal.wav jako osobną ścieżkę od pierwszego taktu. W @Chorus porównaj ją z @Vocal Double i ustaw poziomy”. Wybór z listy wiąże nazwę z identyfikatorem lub ścieżką względną. Jeżeli plik się zmienił albo wybrany obiekt zniknął przed uruchomieniem polecenia z kolejki, sprawdź cel i wskaż go ponownie.

Indeks obejmuje pliki audio bezpośrednio w folderze projektu, podfoldery `Audio`, `Samples`, `Renders` i `References` oraz nagrania projektu w jego katalogu. Ma limit 65 536 pozycji do sprawdzenia i pomija dowiązania. Najpierw przeszukuje `Audio/Imports`. Warto trzymać każdy utwór w oddzielnym katalogu. Narzędzia plikowe działają w obrębie tego katalogu. Gdy plik projektu leży bezpośrednio w katalogu domowym, w którymś z jego katalogów nadrzędnych lub w głównym katalogu dysku, **Open folder** prowadzi do osobnego folderu multimediów dla tego utworu w danych aplikacji. Przy imporcie model dostaje informacje o pliku i wyniku operacji. Samo dodanie pliku nie wysyła próbek dźwięku.

### Rozmowy i dłuższa praca

Pod zakładką **Producer** znajdziesz listę rozmów **Chats** (w wąskim panelu ikonę dymku). **New conversation** zaczyna kolejną rozmowę. Ikona notesu otwiera **Memory**, gdzie możesz zapisać preferencje muzyczne wspólne dla rozmów projektu. Aplikacja dołącza je do kolejnych poleceń, więc nie wpisuj tam kluczy ani haseł. Zegar ze strzałką otwiera **Checkpoints** z zapisanymi wersjami utworu.

Podczas pracy po prawej stronie tego samego paska pojawiają się licznik czasu, pauza i czerwony przycisk zatrzymania. Najedź na licznik, aby sprawdzić, co robi agent. U dostawców rozliczanych za użycie zobaczysz tam też koszt polecenia. Po wstrzymaniu pracy w tych samych miejscach znajdziesz **Resume** i **Discard task**. Najedź na **Paused**, aby przypomnieć sobie treść polecenia.

Historia, szkice, plan, kolejka i migawki są przechowywane lokalnie w podkatalogu `producer` danych stanu aplikacji. Nie trafiają do pliku `.cdz`. Zwykłe projekty są rozpoznawane po ścieżce do pliku. **Save As** przenosi kopię historii do nowego projektu. Ręczne przeniesienie pliku w menedżerze plików nie przenosi archiwum. Kopie robocze z `agent-daw gui` korzystają ze wspólnej historii i folderu importu w obrębie jednej epoki sesji CLI.

Po otwarciu zapisanego projektu edytor wczytuje ostatnią rozmowę. Codex korzysta z tymczasowego wątku. Po restarcie edytor dołącza do pierwszego polecenia aktualny kontekst projektu. Jeżeli korzystasz z tego samego dostawcy, dołącza też skrót rozmowy (do 8 KiB). Podczas pracy kontrolki działają następująco.

| Kontrolka | Działanie |
| --- | --- |
| **Plan** | Pokazuje etapy i postęp, gdy model opublikuje plan. Kliknij pasek nad wiadomością, aby rozwinąć listę. |
| **Queue** lub **Enter** | Dodaje osobne polecenie na koniec kolejki. Po udanym przebiegu agent przechodzi do następnego. W kolejce można usunąć wpis lub ręcznie uruchomić następny przez **Run next**. |
| **Steer** lub **Alt+Enter** | Przerywa bieżący przebieg na granicy operacji i kontynuuje zadanie z dodatkową wskazówką. Podczas pauzy przycisk **Steer & resume** wznawia pracę z tą wskazówką. |
| **Pause** i **Resume** | Wstrzymują i wznawiają zadanie. Można samodzielnie zmienić utwór. Edytor ostrzega o zmianie i przed dalszą edycją wymaga od agenta odczytu bieżącego projektu. |
| **Stop** i **Discard task** | Kończą odpowiednio trwający lub wstrzymany przebieg. Wykonane edycje pozostają w projekcie. Kolejka czeka na decyzję użytkownika. |
| **Checkpoints** | Pozwala zapisać stan ręcznie lub przywrócić wybraną wersję. Edytor zachowuje do 32 migawek. Przywrócenie tworzy kopię stanu sprzed operacji i można je cofnąć przez **Ctrl+Z**. |

Jeżeli w trakcie pauzy podmienisz plik wskazany przez `@`, odśwież listę, wybierz nową wersję z tego samego miejsca i użyj **Steer**. Edytor ponownie sprawdza pliki przed wznowieniem zadania.

Przy kolejnych edycjach edytor zapisuje aktualną wersję roboczą i zachowuje migawki zakończonych etapów. Migawki przechowują ustawienia i odwołania do nagrań. Po usunięciu pliku źródłowego jego dźwięku zabraknie również w starszych wersjach. Zapisuj utwór jak zwykle. Każdy przebieg, również po wznowieniu, ma własny krok cofania.

Jeśli zniknie połączenie z lokalnym Codexem przed pierwszym wywołaniem narzędzia, edytor może spróbować połączyć się ponownie jeden raz. Po edycjach, awarii, wykryciu pętli lub osiągnięciu limitu sprawdź stan utworu i użyj **Resume**. Po awarii najpierw porównaj otwarty projekt z najnowszą migawką. Przy nieznanym wyniku zapisu edytor blokuje powtórzenie zadania. Sprawdź również ewentualny plik wynikowy, użyj **Discard task** i zleć tylko pozostałe czynności. Cofanie projektu nie usuwa wyeksportowanych plików.

### Odsłuch fragmentów przez Codex

Wybierz model z wejściem audio, np. `gpt-6.3-astra`, z listy pod wiadomością w **F10**. Możesz też pozostawić domyślny model Codexa, jeśli obsługuje dźwięk. Zapytaj na przykład „Posłuchaj pierwszych czterech taktów. Czy bas zagłusza stopę?”. Gdy Codex wywołuje **Listen to mix**, aplikacja przygotowuje w pamięci do 15 sekund miksu master w formacie WAV i wysyła je przez Codex do dostawcy modelu. Pozycje w beatach liczą się od zera. Mikrofon i odtwarzanie na żywo pozostają pod kontrolą użytkownika.

Możesz poprosić o sam wokal, klip, szynę, zaznaczone klipy, aktywną pętlę lub referencję. Ścieżkę słychać po tłumiku, przed wysyłkami i obróbką master. Gdy nie zaznaczono klipów, odsłuch zaznaczenia korzysta z pętli. Wybierz referencję w widoku **Mix** lub wskaż plik w projekcie.

Przy poleceniu „Porównaj refren przed i po korekcji” narzędzie `compare_audio` zestawia master z początku bieżącego przebiegu z jego aktualną wersją. Wyrównuje głośność według LUFS lub RMS. Każda wersja może trwać do 15 sekund. W trybie **Ask** trzeba zaakceptować obie, zanim zostanie wysłana którakolwiek. Po wznowieniu punktem odniesienia jest początek nowego przebiegu.

W **Audio sharing** pod wiadomością wybierz tryb udostępniania.

- **Ask** jest domyślny. Przed wysłaniem zobaczysz projekt, zakres, czas trwania, dostawcę i model. **Allow this excerpt** udostępnia wskazany fragment. **Deny** odmawia tego odsłuchu i pozwala agentowi kontynuować pracę. **Stop** przerywa całe polecenie.
- **Allow all** pozwala na kolejne odsłuchy bez pytań we wszystkich projektach do zmiany ustawienia. Wybór tej opcji w oknie pytania też zapisuje tę preferencję.
- **Block** blokuje wysyłanie nowych fragmentów. Agent może nadal korzystać z lokalnych pomiarów.

Zmiana trybu zachowuje wątek. Codex może ponownie przesyłać wcześniejsze nagrania z historią przy kolejnych wiadomościach, również po włączeniu **Block**. Aby kontynuować bez poprzedniego kontekstu, możesz samodzielnie wybrać **New conversation**. Dziennik aplikacji zapisuje parametry operacji i podsumowanie, bez próbek audio.

Odsłuch jest dostępny w czacie Codexa, gdy serwer potwierdzi obsługę audio dla wybranego modelu. Tryb **Explain** i projekty zawierające wtyczki zewnętrzne nie obsługują odsłuchu. Do oceny panoramy, szerokości stereo i poziomów używaj też pomiarów miksera, ponieważ model może otrzymać dźwięk przetworzony do mono.

### Co widzi Codex

Po wysłaniu polecenia edytor uruchamia lokalny proces `codex app-server` przez stdio. Logowaniem i połączeniem z dostawcą modelu zajmuje się Codex. W **AI → AI settings…** możesz wybrać model i poziom rozumowania. Puste pole modelu oraz **Codex default** pozostawiają wybór Codexowi. Aplikacja nie ustala limitu wydatków dla tego dostawcy.

Model dostaje treść wiadomości, opis projektu, ścieżki plików, zaznaczenie, położenie kursora, pętlę, otwarty klip lub urządzenie i wyniki wywołanych narzędzi. Weź to pod uwagę przy pracy z poufnymi nagraniami. Menu **…** w panelu pokazuje ścieżkę do lokalnego pliku `transcript.jsonl`, który zawiera m.in. tekst rozmowy, kontekst i informacje o operacjach. **New conversation** rozpoczyna nową rozmowę. Poprzednią znajdziesz w **Chats**.

### Jak działają ograniczenia

Edytor tworzy tymczasowy wątek z własnymi instrukcjami i listą funkcji pobraną z wbudowanego serwera MCP. Wymaga potwierdzenia izolacji przez `thread/start` przed wysłaniem pierwszej wiadomości. Własne narzędzia Codexa, powłoka, przeglądanie internetu i dodatkowe serwery MCP z konfiguracji użytkownika są wyłączone. Wywołania funkcji trafiają przez `item/tool/call` do lokalnego serwera edytora. Nie trzeba konfigurować osobnego procesu `agent-daw mcp`.

- Agent może np. dodawać ścieżki i klipy, pisać partie MIDI, zmieniać ustawienia wbudowanych urządzeń i analizować miks. **Explain** korzysta z osobnego wątku tylko do odczytu.
- Otwieranie, zastępowanie i zapis projektu, zarządzanie presetami użytkownika oraz ładowanie wtyczek CLAP i VST3 pozostają po stronie użytkownika. Jeśli projekt zawiera takie wtyczki, operacje wymagające ich uruchomienia do analizy lub renderowania są zablokowane.
- Narzędzia plikowe działają w folderze projektu, a przed jego zapisaniem w folderze sesji czatu. Mogą też odczytać wybrane nagranie referencyjne i próbki fabryczne. Cofnięcie edycji nie usuwa wyeksportowanych plików.
- **Stop** przerywa turę i pozostawia wykonane edycje w jednym kroku historii. Po przerwaniu lub utracie połączenia następne polecenie trafi do nowego wątku z aktualnym opisem projektu. Przed ponowieniem sprawdź stan utworu. Aplikacja nie ponawia automatycznie przerwanych edycji.

### Wykrywanie Codex CLI

Jeśli czat lub lista modeli nie działa, sprawdź w terminalu `codex --version`. Jeśli CLI się uruchamia, sprawdź `codex login status`. W razie braku potwierdzenia izolacji zaktualizuj Codex CLI. Obsługę [protokołu app-server](https://developers.openai.com/codex/app-server/) sprawdzono w wersji 0.180.0.

Na macOS aplikacja uruchomiona z Findera lub Docka może mieć inny `PATH` niż Terminal. Edytor najpierw sprawdza `PATH`, a potem m.in. `~/.local/bin`, `~/.bun/bin`, `~/.volta/bin`, `/opt/homebrew/bin` i `/usr/local/bin`. Jeśli instalacja przez Bun lub npm wymaga Node.js, edytor szuka też polecenia `node`. Uzupełnia ścieżkę tylko dla procesu Codexa.

Przy niestandardowej instalacji sprawdź `command -v codex` i w razie potrzeby `command -v node`. Jeśli Codex działa w Terminalu, możesz stamtąd uruchomić edytor, żeby odziedziczył ten sam `PATH`. Dla instalacji w `/Applications` użyj `"/Applications/Agent DAW.app/Contents/MacOS/agent-daw-gui"`. Jeśli korzystasz z instalatora `install.sh`, domyślna ścieżka to `"$HOME/Applications/Agent DAW.app/Contents/MacOS/agent-daw-gui"`.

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
| `daw_knowledge_search` | `{"query":"bass disappears in mono","kind":"guide","limit":3}` |
| `daw_knowledge_get` | `{"id":"G019"}` |

[`daw_humanize`](humanize.md) przygotowuje wykonania istniejącego klipu MIDI. Aby zatwierdzić wariant B, przekaż obiekt `structuredContent.data.b.apply` jako argumenty kolejnego wywołania tego samego narzędzia. Zawiera ustawienia, zakres, epokę i rewizję z porównania.

W `daw_command` możesz przekazać także `epoch`, `rev` i `request_id` jako pola obiektu. Nie umieszczaj nazwy programu w `argv`. Odczytuj `structuredContent.ok`, `epoch`, `rev` oraz `data` i sprawdzaj `isError`. Katalog sesji ustala się przy starcie serwera. Konto uruchamiające ma dostęp do plików i do wykonywalnego kodu wtyczek. Korzystaj z zaufanych klientów i urządzeń. Izolacja procesu chroni głównie przed awarią wtyczki.

Polecenie `tools` pokazuje dodatkowe narzędzia silnika. `tools NAZWA` opisuje ich schemat. `tool NAZWA JSON` wywołuje narzędzie z oryginalnymi typami Cadenzy, w tym UUID z `tool get_project`. Ten interfejs umożliwia m.in. edycję ekspresji pojedynczych nut, strojenie wokalu, pracę z samplerem i korekcję względem wzorca.

```sh
agent-daw tools set_tempo
agent-daw tool set_tempo '{"bpm":120,"at_beat":16}'
agent-daw tool get_project
```

## Przegląd produkcji

W **F10** możesz poprosić „Porównaj zwrotkę z refrenem. Sprawdź bas w mono i wskaż, gdzie melodia dokładnie się powtarza. Zostaw projekt bez zmian”. Narzędzie `review_production` mierzy miks lokalnie i zwraca raport bez próbek audio. Działa też w trybie **Explain**. W czacie obowiązują [ograniczenia dotyczące wtyczek](#jak-działają-ograniczenia).

```sh
agent-daw tools review_production
agent-daw --json tool review_production '{}'
agent-daw --json tool review_production '{"start_beat":16,"end_beat":80,"bars_per_section":4}'
```

W MCP stdio użyj `daw_command` z argumentami `{"argv":["tool","review_production","{}"]}`. Bez `request_id` sesja zwalnia transakcję przed renderem. Wynik zawiera `epoch` i `rev` analizowanej wersji. Jeśli w międzyczasie ktoś zmienił projekt, powtórz pomiar. Gdy CLI zgłosi ostrzeżenia renderu jako błąd 30, sprawdź źródła dźwięku i urządzenia.

- Pozycje liczą ćwierćnuty od zera. `end_beat` wyznacza pierwszą pozycję poza zakresem. Bez podanego końca pomiar całego miksu obejmuje też wybrzmienie efektów. Aby je pominąć, ustaw `tail` na `false`. Sekcje zawsze kończą się najpóźniej na końcu analizowanego fragmentu.
- Domyślnie narzędzie dzieli utwór według znaczników. Gdy wewnątrz zakresu nie ma znaczników lub jest ich więcej niż 15, korzysta z siatki taktów. `bars_per_section` pozwala wybrać od 1 do 32 taktów na sekcję. Raport mieści do 16 sekcji. Limit przed wybrzmieniem wynosi 86 400 000 ramek, czyli 30 minut przy domyślnych 48 kHz.
- W `sections` pole `delta_lu` pokazuje zmianę głośności względem poprzedniej sekcji, a `bass_rms_db` poziom basu poniżej 120 Hz. Porównaj także `entry_delta_lu`. Pokazuje, o ile głośniejsza lub cichsza jest pierwsza sekunda po przejściu od ostatniej sekundy przed nim. W `translation` odczytasz m.in. stratę energii basu po zsumowaniu do mono i stratę po ograniczeniu sygnału mono do pasma 250 Hz–6 kHz. Ten drugi pomiar przybliża odsłuch na małym głośniku. `null` oznacza brak pomiaru.
- `arrangement.findings` wskazuje dokładne powtórzenia fraz lub stałą liczbę nut przy jednakowej sile uderzeń przez co najmniej osiem pełnych taktów. Analiza omija m.in. rozpoznane partie perkusji i basu oraz ścieżki z aktywnym arpeggiatorem. Pokazuje do sześciu wskazówek. Przy `arrangement.truncated: true` sprawdź [zakres i limity analizy MIDI](contracts/cadenza-analysis.md#written-midi-evidence).

Potraktuj `checks` i wskazówki MIDI jako miejsca do odsłuchu. Jeśli powtórzenie podtrzymuje rytm lub rozpoznawalność motywu, zachowaj je. Przed zmianą końcówki sprawdź, czy klip ma połączone kopie. Przed zmianą i po niej porównaj ten sam zakres. Zacznij kilka uderzeń przed przejściem, żeby uwzględnić wybrzmienie wcześniejszych nut i efektów.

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
