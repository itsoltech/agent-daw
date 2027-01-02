# Agent DAW

Agent DAW to wielościeżkowa stacja do tworzenia muzyki, miksu i masteringu na Linuksie, Windows i macOS. Tę samą sesję możesz edytować w oknie programu, z terminala i przez klienta AI obsługującego MCP. Historia zmian, transakcje, analiza miksu i kontrola eksportu działają lokalnie. Sprawdź [wyniki pomiarów](docs/verification.md) dla wersji 0.1.0.

![Night Ferry w Agent DAW podczas odtwarzania. Widać aranżację, MIDI, ścieżkę audio, wysyłki i mikser.](docs/studio.png)

## Uruchomienie

[Pobierz najnowsze wydanie Agent DAW](https://github.com/itsoltech/agent-daw/releases/latest). Wersję testową 0.1.0 zaktualizuj ręcznie. Od wersji 0.2.0 możesz użyć wbudowanego aktualizatora.

[Instalacja i przenoszenie projektów](docs/platforms.md) zawiera instrukcje dla wszystkich systemów oraz opis testów. W paczce uruchom `agent-daw-gui`, aby otworzyć edytor. Terminal i klienci MCP używają `agent-daw`.

| System | Sterownik domyślny | Dodatkowe opcje | Pakiety |
| --- | --- | --- | --- |
| Linux x86-64 | ALSA | JACK, również przez PipeWire z obsługą JACK | tar.gz, AppImage |
| Windows x64 | WASAPI | ASIO w osobnej kompilacji MSVC | ZIP, instalator EXE |
| macOS 11+ na Apple Silicon i Intel | CoreAudio | MIDI przez CoreMIDI | uniwersalny DMG |

### Z repozytorium

Na Linuksie potrzebujesz aktualnego stabilnego Rust, Git, pkg-config, ALSA i kompilatora C. Wariant z rozciąganiem audio wymaga C++ i libclang. Na Ubuntu 24.04 pakiety systemowe to `build-essential pkg-config libasound2-dev libclang-dev`. Dla okna na X11 lub XWayland zainstaluj też `libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2` i sterownik Vulkan.

```sh
git clone https://github.com/itsoltech/agent-daw.git
cd agent-daw
./scripts/cargo-linux build --locked --release --bins --features desktop,stretch,mp3
./agent-daw gui
```

W repozytorium polecenie `./agent-daw` uruchamia lokalny program z `target/release`. Przy pierwszym wywołaniu bez gotowego pliku wykonywalnego buduje wersję z edytorem. Po zmianach źródeł ponów kompilację. Poniższe polecenia budują lżejszą wersję CLI i MCP bez okna i wyświetlają pomoc.

```sh
./scripts/cargo-linux build --locked --release
target/release/agent-daw help
```

Skrypt `scripts/cargo-linux` pozwala też budować bez pakietu deweloperskiego ALSA na komputerze z zainstalowaną biblioteką `libasound.so.2`. Używa dostarczonych w `alsa-sys` powiązań i tworzy w `target` lokalne dowiązanie dla linkera.

Edytor zachowuje zgodność z projektami `.cdz` i archiwami `.cdzpack`. Przy pierwszym uruchomieniu kopiuje ustawienia okna i edytora z poprzedniej wersji, jeśli nie ma jeszcze własnych. Oryginał pozostaje na dysku.

W **Help → Check for updates…** możesz [sprawdzić dostępność aktualizacji](docs/platforms.md#aktualizacje), przeczytać opis i zatwierdzić pobranie oraz instalację. W terminalu użyj `agent-daw update --check` lub po zamknięciu edytora `agent-daw update --install`.

W **Help → Report a problem… → Copy report** możesz skopiować opis problemu i informacje o systemie. Aplikacja nie wysyła raportu.

[Proces wydawniczy](docs/releases.md) wymaga podpisów Azure Artifact Signing na Windows oraz Developer ID i notaryzacji Apple na macOS. Domyślne paczki testowe z Actions powstają bez dostępu do certyfikatów.

### Z lokalnej paczki linuksowej z utworem demonstracyjnym

W rozpakowanej paczce linuksowej otwórz katalog `Agent-DAW` i uruchom `./agent-daw gui` lub `./agent-daw help`. Do obsługi okna potrzebujesz środowiska graficznego i sterownika zgodnego z wgpu. Kompozycja, analiza i eksport z CLI działają również na serwerze bez monitora i karty audio.

Paczka zawiera przykładowy utwór. Aby otworzyć go bezpośrednio w edytorze, uruchom `./Demo.sh` i naciśnij spację. Poniższe polecenia otwierają ten sam utwór we wspólnej sesji GUI, CLI i MCP. Po zapisaniu i zamknięciu okna możesz wyeksportować miks z terminala.

```sh
./agent-daw project open "Demo/Night Ferry.cdz"
./agent-daw gui
./agent-daw render "Mój miks.flac" --bit-depth 24 --strict
```

Archiwum `Agent-DAW-source.tar.gz` zawiera kod projektu oraz kopie źródeł zależności Linuksa w `dependencies/`. Pliki `.crate` to archiwa tar.gz. Standardowa kompilacja pobiera przypięte zależności przy pierwszym użyciu Cargo. Aby samodzielnie utworzyć obie paczki z repozytorium Git, wygeneruj poniższy przykład w `.local/demo`, a następnie uruchom `python3 scripts/package-linux.py --demo .local/demo` w Pythonie 3.11 lub nowszym. Paczki trafiają do `dist/`.

## Czat z Codexem w edytorze

1. Zainstaluj [Codex CLI](https://developers.openai.com/codex/cli/) i uruchom w terminalu `codex login`. Edytor szuka polecenia `codex` w `PATH`. Na macOS sprawdza też [typowe miejsca instalacji Codexa i Node.js](docs/session.md#wykrywanie-codex-cli).
2. Otwórz projekt i naciśnij **F10** lub wybierz **AI → AI producer chat**. W nowych ustawieniach domyślnie działa Codex. Jeśli masz już zapisanego dostawcę, w **AI → AI settings… → Provider** wybierz **Codex**.
3. Zaznacz ścieżkę i napisz „Dodaj na tej ścieżce cztery takty basu od kursora. Dopasuj partię do akordów i nie zmieniaj innych ścieżek”. **Enter** wysyła wiadomość, a **Shift+Enter** dodaje nowy wiersz. Aby otrzymywać odpowiedzi po polsku, w **Reply language → Other…** wpisz `polski`.

Pod wiadomością możesz [wyszukać model, zapisać go w ulubionych i zmienić poziom rozumowania](docs/session.md#model-i-poziom-rozumowania). Nazwa dostawcy otwiera pełne ustawienia. W **Audio sharing** sprawdzisz, czy Codex może otrzymywać fragmenty nagrań.

**Własny wokal** możesz dodać wprost z czatu. Kliknij ikonę folderu obok **@**, skopiuj nagranie do otwartego folderu `Audio/Imports` i wybierz je z listy po wpisaniu `@`. Napisz na przykład „Dodaj @Lead Vocal.wav od początku projektu. Ustaw poziom wokalu i sprawdź, czy słychać go w refrenie”. Import odbywa się lokalnie. Odsłuch przez model ma osobne ustawienie zgody.

**Chats** przełącza rozmowy w projekcie. **Memory** przechowuje wskazówki, np. „Zachowaj naturalny oddech wokalisty”. Przy dłuższej pracy możesz otworzyć plan, użyć **Pause** i **Resume**, doprecyzować cel przez **Steer** albo dodać następne polecenie przez **Queue**. **Stop** zatrzymuje pracę i pozostawia kolejkę do ręcznego uruchomienia. **Ctrl+Z** cofa edycje z ostatniego przebiegu. **Checkpoints** pozwala wrócić do wcześniejszego stanu. Projekt zapisujesz samodzielnie.

Edytor udostępnia Codexowi wbudowane narzędzia DAW. Nie musisz uruchamiać serwera ani edytować plików konfiguracyjnych.

W **F10** możesz też poprosić o [równoległą pracę subagentów](docs/session.md#równoległa-praca-subagentów), np. „Przydziel osobnych subagentów do perkusji, basu i klawiszy, a potem sprawdź wspólny miks”. Kolory kursorów odpowiadają nazwom wykonawców w czacie. **Stop** zatrzymuje całą grupę, a **Ctrl+Z** cofa jej edycje w jednym kroku.

Rozwiń operację, żeby zobaczyć jej parametry, podgląd nut, wykres lub pomiary. Modele z wejściem audio, np. GPT-6.3 Astra, mogą [odsłuchiwać fragmenty miksu](docs/session.md#odsłuch-fragmentów-przez-codex). Domyślnie aplikacja pyta o zgodę na każdy nowy fragment. Zmiana zgody zachowuje rozmowę, więc wcześniej wysłany dźwięk może wrócić do dostawcy z historią.

Sprawdzono z Codex CLI 0.180.0. Wymagana jest obsługa `isolatedDynamicTools`. Obowiązują limity konta Codex. [Zakres dostępu, dane wysyłane do modelu i rozwiązywanie problemów](docs/session.md#czat-w-edytorze).

## Pierwsze nagranie i utwór

W sesji graficznej możesz dodawać ścieżki, rysować nuty, nagrywać i edytować ujęcia. Aby pracować wymiennie z CLI i oknem, zacznij od `project new` lub `project open` i uruchom `./agent-daw gui` bez ścieżki. Zapisz edycję w otwartej kopii przez **Ctrl+S** i zamknij okno. CLI przyjmie zmiany jako jeden krok historii, jeśli w tym czasie nikt nie zmienił rewizji. Przy konflikcie pozostaje kopia, której ścieżkę program wypisał podczas startu. `gui PLIK.cdz` otwiera plik niezależnie od aktywnej sesji. Zapis z GUI nie aktualizuje sesji na żywo.

Wersja bez sprzętu audio może od razu zbudować cały utwór [Night Ferry](examples/README.md) z partiami MIDI i syntezowanymi bębnami. Wymaga Pythona 3.9 lub nowszego i nowego katalogu wynikowego.

```sh
python3 examples/night_ferry.py --bin target/release/agent-daw --out .local/demo
./agent-daw project open ".local/demo/Night Ferry.cdz"
./agent-daw snapshot --compact
./agent-daw gui
```

Poniższy przykład tworzy nowy projekt bez dodatkowych wtyczek. Nuty zapisano jako wysokość MIDI, początek, długość i siłę uderzenia. Jednostką czasu jest ćwierćnuta.

```sh
./agent-daw project new Szkic --tempo 100 --meter 4/4
./agent-daw track add Keys --instrument builtin:electric_piano
./agent-daw midi clip add @t1 --start 0 --length 4
./agent-daw midi notes add @c1 --note 54,0,2,90 --note 61,0,2,80 --note 64,0,2,74 --note 69,2,1,92
./agent-daw clip duplicate @c1 --at 4 --linked
./agent-daw apply --atomic --op "track add Room --type bus" \
  --op "fx add @b1 builtin:reverb" --op "send @t1 @b1 -16dB" --op "pan @t1 -0.15"
./agent-daw analyze mix --cache
./agent-daw master --dry-run --target-lufs -14 --true-peak -1
./agent-daw project save Szkic/Szkic.cdz
./agent-daw render Szkic/Mix.wav --bit-depth 24 --sample-rate 48000 --strict
./agent-daw export stems Szkic/Stems --format flac --stems buses
```

`master --dry-run` mierzy proponowane ustawienia na kopii. Pomiń `--dry-run`, żeby zastosować wynik spełniający zadany poziom głośności i pułap true peak. W przykładzie eksport zachowuje oryginalny miks. Przy eksporcie końcowym korzystaj z `render` i `export stems` w CLI lub MCP. Natywne okno ma własny mechanizm eksportu Cadenzy, który może pominąć niedostępną wtyczkę.

## Porównaj przejścia i brzmienie

W **F10** poproś producenta „Sprawdź wejście drugiego refrenu, bas w mono i powtarzalność melodii. Wskaż miejsca do odsłuchu i zostaw projekt bez zmian”. [Przegląd produkcji](docs/session.md#przegląd-produkcji) porównuje całe sekcje oraz sekundy po obu stronach przejścia. Z terminala uruchom `agent-daw --json tool review_production '{}'`.

## Produkcja elektroniczna

Wybierz [Skyline](examples/electronic/skyline.cdz) (128 BPM), [Polar Lights](examples/electronic/polar_lights.cdz) (90 BPM) lub [Afterglow](examples/electronic/afterglow.cdz) (126 BPM). Otwórz projekt w edytorze 0.8.0. Wszystkie partie, efekty i automatyka są edytowalne. Utwory korzystają wyłącznie z wbudowanych urządzeń.

W **F6 → Devices** wybierz **Poly Synth**. Zacznij od jednego z 250 presetów, ustaw szerokość unison i narysuj przebieg LFO. Na ścieżce z akordami wybierz **F7 → Arp → Cascade**. Dodaj **Volume Shaper**, żeby obniżyć głośność na początku każdego uderzenia albo sterować nią ze ścieżki stopy. [Przewodnik po produkcji elektronicznej](docs/electronic.md) opisuje też import własnych tablic fal WAV i pracę z agentem w F10.

## Instrumenty akustyczne i gitary

Wbudowany sampler oferuje [34 brzmienia akustyczne i sześć gitarowych](docs/mixer.md#instrumenty-akustyczne). W `assets/samples` znajdziesz 838 nagrań instrumentów w formacie FLAC (około 75 MB) oraz 256 próbek zestawów perkusyjnych. Brzmienia i efekty działają offline.

W przeglądarce (**F6**) wybierz **Devices → Acoustic** lub **Guitar**. W sekcji **Acoustic** instrumenty są pogrupowane w rodziny. Możesz szukać po polsku, np. `skrzypce`, `fortepian` lub `kotły`. Przeciągnij instrument pod ostatnią ścieżkę, żeby utworzyć nową, albo na ścieżkę MIDI, żeby zmienić jej brzmienie.

Zaznacz ścieżkę **Grand Piano** i naciśnij **F7**. Na pustej ścieżce otworzy się nowy, jednotaktowy klip. Naciśnij **P** i kliknij trzy razy w tym samym wierszu siatki. Przytrzymaj **Alt** i obracaj kółkiem myszy nad kolejnymi nutami. Ustaw siłę uderzenia (velocity) na około 30%, 60% i 85%, żeby usłyszeć trzy różne ataki młoteczka.

W 13 brzmieniach powtórzenia tej samej nuty uruchamiają na zmianę różne nagrania. Na **Staccato Violins** usłyszysz dwa pociągnięcia smyczka, na **Electric Guitar** cztery uderzenia w strunę. W [ustawieniach samplera](docs/mixer.md#ustawienia-samplera) możesz też zróżnicować ataki (**Variation**) i dodać wibrato do długich nut (**Vibrato**).

Na początek wybierz **Electric Guitar** i dodaj na tej samej ścieżce **Effects → Guitar Amp**. Porównaj **Clean Combo** z **British Crunch**. Do rytmicznego grania wstaw **Wah** przed wzmacniaczem. [Gitary i przykładowe ustawienia efektów](docs/mixer.md#gitary-i-efekty-gitarowe).

W [projekcie After Hours](examples/after_hours.cdz) wypróbujesz **Drum Designer**, **Hybrid Synth**, cztery warstwy **Instrument Rack** i efekt **Vintage**. Żeby kilka instrumentów zabrzmiało w tej samej przestrzeni, w mikserze wybierz **+ Send → New · Studio Room**, a na pozostałych ścieżkach wyślij sygnał do utworzonej szyny.

## Strojenie wokalu

Zaznacz ścieżkę audio z jednym głosem i wybierz **Track → Vocal Tune…**. To samo polecenie znajdziesz pod prawym przyciskiem myszy na klipie. Otwiera wbudowany efekt **Pitch Correct** dla całej ścieżki. Przy pierwszym użyciu dodaje go na początku łańcucha. Jeśli efekt już istnieje, zachowuje jego ustawienia i stan włączenia.

![Wokal w a-moll z korekcją Modern Pop w trybie Live. Szara linia pokazuje oryginalną wysokość dźwięku, niebieska po korekcji.](docs/vocal-tune.png)

1. Ustaw **Key** i **Scale** zgodnie z utworem, np. **A** i **Minor** dla a-moll. Jeśli nie znasz tonacji, zacznij od **Chromatic**. Możesz też wskazać ścieżkę MIDI jako źródło melodii.
2. Wypróbuj **Natural** i **Hard Tune** na tej samej frazie. Zmiana stylu zachowuje tonację. Zwiększ **Tolerance**, żeby zostawić drobne odchylenia, a **Humanize**, żeby zachować wibrato na długich nutach. **Formant** zmienia barwę głosu.
3. Przed nagraniem załóż słuchawki i wybierz **Live**. W menu **No input** wybierz kanał mikrofonu, uzbrój ścieżkę do nagrania i pod prawym przyciskiem myszy na ikonie głośnika wybierz **Auto**. Słyszysz korekcję, a plik WAV zachowuje oryginalny głos. Przy 48 kHz sam efekt dodaje 8,1 ms w trybie **Live** (od 80 Hz) i 20,1 ms w **Studio** (od 50 Hz). Do niskich głosów i miksu wybierz **Studio**. Przy odtwarzaniu silnik kompensuje opóźnienie.
4. Żeby zmienić melodię nagrania, zaznacz klip i wybierz **Track → Edit notes…**. Narzędziem **Pitch** przeciągnij nutę w górę lub w dół. Aby zmienić samą końcówkę, kliknij dwukrotnie w miejscu podziału i przesuń drugą część. Edytor działa również bez efektu **Vocal Tune**.

W otwartym edytorze **Notes** zaznacz nutę i napisz w czacie „Przenieś drugą połowę zaznaczonej nuty na C4, zachowaj wibrato”. Agent widzi zaznaczenie, tonację i ustawienia **Snap** oraz **Blend**. Żeby włączyć automatyczną korekcję całej ścieżki, napisz „Ustaw na wokalu Modern Pop w a-moll w trybie Studio”.

[Ręczna edycja wokalu](docs/edit.md#ręczna-edycja-wokalu) · [Polecenia dla agenta](docs/edit.md#edycja-wokalu-przez-agenta) · [Nagrywanie z odsłuchem](docs/live.md#nagrywanie-z-korekcją-wokalu) · [Sterowanie przez CLI i MCP](docs/mixer.md#korekcja-wokalu-w-czasie-rzeczywistym)

## Porównanie wykonań MIDI

Zaznacz klip MIDI, otwórz piano roll (**F7**) i kliknij **Humanize** obok **Quantize**. Możesz też wcześniej zaznaczyć tylko część nut. Program proponuje dla **A** jeden z [21 profili gry](docs/humanize.md#profile). Rozpoznaje 40 brzmień samplera, uwzględnia ustawienia syntezatorów, zestawy perkusyjne, warstwy Instrument Rack i włączony arpeggiator. Wariant **B** zaczyna od **Tight**.

Na perkusji spróbuj **Club Drums**, żeby urozmaicić hi-hat i zachować czas każdego uderzenia stopy. Na skrzypcach wybierz **Bowing** i zwiększ **Phrasing**, żeby fraza narastała i cichła. **Expression** dodaje delikatne zmiany w trakcie długich nut. Suwaki [Anchor i Preserve timing](docs/humanize.md#puls-fraza-i-ekspresja) ograniczają przesunięcia wejść na pulsie i nut już zagranych poza siatką.

Naciśnij spację i przełączaj **Original**, **A** i **B**. Dobierz siłę zmian suwakiem **Amount** i zatwierdź wybrane wykonanie przez **Apply A** lub **Apply B**. W [przykładzie „Kalka”](docs/humanize.md) usłyszysz wpływ swingu, opóźnienia werbla i zmiennych akcentów na tle tej samej partii basu.

Żeby zmienić tylko dynamikę podczas odtwarzania, w inspektorze ścieżki instrumentalnej ustaw [Velocity variation](docs/mixer.md#dynamika-podczas-odtwarzania) na 25%. Działa też na kolejne kroki arpeggiatora. Nuty w klipie pozostają bez zmian. W Poly Synth osobne pokrętło [Variation](docs/electronic.md#równa-stopa-i-zmienne-akcenty) różnicuje barwę i obwiednię kolejnych ataków.

W trybie **Song** wybierz **Pocket Drums** na klipie perkusji. Pod **Play together** przypisz pozostałym klipom role **Pocket Bass**, **Pocket Keys** i **Pocket Melody**. Partie [dzielą wspólny puls](docs/humanize.md#wspólna-fraza-pocket). Po zatwierdzeniu jedno cofnięcie przywraca wszystkie partie.

```sh
python3 examples/humanize.py --out .local/kalka
./agent-daw gui .local/kalka/Kalka.cdz
```

## Podręcznik

| Zadanie | Instrukcja |
|---|---|
| Nagranie audio, MIDI, wybór wejścia i monitoring | [Odsłuch i nagrania](docs/live.md) |
| Klipy, aranżacja, nuty, kwantyzacja, akordy i perkusja | [Edycja](docs/edit.md) |
| Profile wykonawcze, porównanie A/B i eksport odsłuchów | [Humanizacja MIDI](docs/humanize.md) |
| Instrumenty, efekty, CLAP, VST3, routing i automatyka | [Mikser](docs/mixer.md) |
| LUFS, szczyty, maskowanie, wzorzec, korekta i limiter | [Analiza i mastering](docs/analysis.md) |
| WAV, FLAC, dithering, normalizacja i osobne ścieżki | [Eksport](docs/export.md) |
| Krótkie ID, stronicowanie, inspekcja i różnice | [Odczyt projektu](docs/references.md) |
| Linux, Windows, macOS, sterowniki, instalacja i migracja | [Platformy](docs/platforms.md) |
| `knowledge search`, `knowledge get` | [`knowledge.md`](docs/knowledge.md) |
| Production tools, vocal edits, mix diagnostics and delivery | [`production-tools.md`](docs/production-tools.md) |
| Klient AI, sesje, historia, błędy i bezpieczeństwo zmian | [CLI i MCP](docs/session.md) |
| Cztery utwory przez MCP, testy 28 konfiguracji CLAP i VST3 | [Utwory i testy wtyczek](docs/lab.md) |
| Testy odbiorcze, pomiary i ograniczenia | [Weryfikacja](docs/verification.md) |

## Źródła i licencja

Agent DAW i Cadenza są dostępne na licencji [GPL-3.0-or-later](LICENSE). Dziękujemy [autorom Cadenzy](https://github.com/Pep3M/cadenza/graphs/contributors) za silnik, edytor i narzędzia. Agent DAW jest forkiem, który zachowuje historię [Cadenzy 0.3.3](https://github.com/Pep3M/cadenza/tree/6bd80233c20482eba53167233f065039ea42fc36) i [oryginalny README](README-Cadenza.md). Moduły silnika są kompilowane z lokalnego katalogu [crates](crates). Zależności określają [Cargo.toml](Cargo.toml) i [Cargo.lock](Cargo.lock). Nazwy pakietów `cadenza-*` i część ścieżek danych pozostały zgodne z projektem źródłowym. Wtyczki zewnętrzne, nagrania użytkownika i biblioteki sampli mają własne licencje. Repozytorium nie zawiera binariów wtyczek.
