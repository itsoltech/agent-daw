# Cztery produkcje i testy wtyczek przez MCP

Próby wykonano 30 grudnia 2026 r. na Ubuntu 24.04 x86-64, w trybie offline bez okna i bez urządzenia audio. [Wyniki pomiarów](lab-results.json) zawierają ustawienia, pomiary poszczególnych wtyczek i porównania renderów. Są to wyniki konkretnej instalacji i wersji plików. Odsłuch, obciążenie w czasie rzeczywistym i inne systemy operacyjne wymagają osobnych prób.

## Co powstało

Każdy skrypt uruchamia lokalny proces `agent-daw mcp`. Partie instrumentalne, MIDI, import próbek, routing, automatyka, efekty, zapis i render przechodzą przez ten sam interfejs. Python tworzy także materiał źródłowy, m.in. uderzenia bębnów, szum fal i syntetyczne samogłoski. Nie użyto nagrań wokalistów.

| Utwór i skrypt | Tempo | Długość | Miks, LUFS-I | Master, LUFS-I | Szczyt mastera, dBTP |
|---|---:|---:|---:|---:|---:|
| [Neon Relay](../examples/lab/neon_relay.py) | 122 | 74,75 s | −20,00 | −13,13 | −1,41 |
| [Glass Orchard](../examples/lab/glass_orchard.py) | 84 | 72,86 s | −20,17 | −16,00 | −1,42 |
| [Low Tide Radio](../examples/lab/low_tide.py) | 84 | 80,00 s | −21,01 | −14,13 | −1,36 |
| [Prąd](../examples/lab/prad.py) | 132 | 67,27 s | −19,10 | −13,52 | −1,39 |

- **Neon Relay** ma melodię z Surge XT, synkopowany bas i grupę perkusji z LSP Compressor Stereo. Po spokojniejszej części z arpeggiem wraca zmieniony refren.
- **Glass Orchard** ma metrum 6/8 i 431 nut. Własny program sześciu operatorów Dexed gra dzwonki. TAL-Reverb-4 pracuje na oddzielnym powrocie.
- **Low Tide Radio** łączy instrumenty MIDI z syntetycznym głosem stroikowym oraz bębnami audio. Automatyka wysyła wybrane uderzenia i końcówki fraz do Tape Echo 2.
- **Prąd** łączy rytm UK garage z syntezą formantową sylab. Na ścieżce głosu pracują ADT, ZL Equalizer 2 i delay. Fire dodaje przesteru do partii basu.

[Wspólny skrypt](../examples/lab/daw_mcp.py) zapisuje projekt `session.cdz` z pustą sumą i miks stereo `mix.wav` w 32-bitowym formacie float. Następnie tworzy osobny `master.cdz` z tym WAV-em, korekcją, kompresją i limiterem z nadpróbkowaniem 4×. Dzięki temu kolejne próby masteringu korzystają z tych samych próbek. Wtyczki zewnętrzne pozostają w aranżacji. Każdy master przeszedł rygorystyczny eksport stereo FLAC 24-bit / 48 kHz z zerem przesterowanych próbek. Niezależny pomiar FFmpeg zgodził się z DAW w granicach 0,1 LU i 0,1 dB.

[Próba ponownego otwarcia](../tests/lab/reopen.py) porównuje cały miks, sumę grup i wersję do przenoszenia. W tym przebiegu każdy z czterech miksów WAV odtworzył się identycznie co do próbki. Różnice przy innych ustawieniach efektów opisano poniżej. Archiwum `session.zip` zawiera `Mix.cdz`, `Master.cdz`, pliki FLAC grup oraz `Score.mid`. Otwórz projekt po rozpakowaniu całego folderu. W tych wersjach efekty kanałów są już zapisane w audio. Można zmieniać proporcje grup, a w `Master.cdz` również ustawienia sumy. Wersje przenośne wykorzystują kolejno 7, 2, 9 i 6 grup. Maksymalna różnica RMS względem oryginalnego mastera wyniosła 0,033% RMS sygnału po zaokrągleniu w górę. Sam MIDI nie zawiera próbek ani brzmień. Do pełnej edycji wtyczek i nut służą generatory oryginalnych sesji, które korzystają z lokalnych ścieżek do wtyczek.

## Co można zrobić przez MCP

Oficjalny [klient Python MCP](../tests/lab/sdk_session.py) w wersji 1.30.0 uzgodnił wersję protokołu `2025-11-25` przez stdio. Serwer zgłasza nazwę `agent-daw` i wersję pakietu. Natywnego serwera ACP nie ma. Cztery generatory wykonały łącznie 359 wywołań narzędzi, bez wliczania dodatkowych prób i kontroli po otwarciu.

| Narzędzie | Wywołania w generatorach | Rola |
|---|---:|---|
| `daw_command` | 285 | Wywołanie polecenia, w tym skanowanie, edycja, aranżacja, zapis, pomiary i render |
| `daw_apply` | 66 | Kilka operacji jako jedna zmiana z kontrolą rewizji |
| `daw_snapshot` | 4 | Skrócony odczyt stanu projektu i referencji |
| `daw_help` | 4 | Informacje o składni |

Polecenie `tools` przez `daw_command` zwróciło katalog 74 operacji silnika. Testy korzystają z wybranych operacji, w tym `list_presets`, `load_preset` oraz `set_output_routes`. Liczba 74 określa rozmiar katalogu.

Dwa procesy MCP próbowały zmienić tę samą rewizję. Jeden zapis się udał, drugi zwrócił kod 12. Błąd w drugim kroku transakcji wycofał pierwszy krok. Ponowienie tego samego żądania po restarcie zwróciło pierwotną odpowiedź bez kolejnej zmiany. Sprawdzono także cofanie i ponawianie, unieważnienie starej epoki i analizy, automatyzację, eksport MIDI, WAV, FLAC i stemów oraz odmowę nadpisania pliku.

## 28 konfiguracji CLAP i VST3

Sprawdzono wszystkie 20 pozycji zestawienia wtyczek. Z pakietu Zam użyto dwóch urządzeń. Łącznie to 21 nazw w 28 kombinacjach urządzenia i formatu. Wybrano konkretne wersje i ustawienia. W 25 próbach udało się uzyskać sygnał przez MCP, jedna wymagała przygotowania stanu poza MCP, a dwie dały ciszę. Działanie efektu oznacza mierzalną zmianę po edycji lub włączeniu. Powtarzalność próbek to osobny wynik.

| Zakres | CLAP | VST3 | Wynik |
|---|---|---|---|
| [Instrumenty i tor miksu](../tests/lab/chain.py) | Surge XT, Dexed, TAL-Reverb-4, Tape Echo 2 | LSP Compressor Stereo | 5 z sygnałem. Dwa efekty przestrzenne potrafią dać różny przebieg |
| [Instrumenty i samplery](../tests/lab/instruments.py) | Cardinal Synth, sfizz, Shortcircuit XT | Cardinal Synth, sfizz, Shortcircuit XT | 3 z sygnałem przez MCP, 1 częściowo, 2 ciche |
| [Korekcja i dynamika](../tests/lab/zl_fire.py) | Fire | ZL Equalizer 2, ZL Compressor, ZL Limiter | 4 z sygnałem. Próbę dwóch parametrów limitera opisano oddzielnie |
| [Mastering i barwa](../tests/lab/color.py) | master_me, Airwindows Consolidated, ZaMultiCompX2, ZaMaximX2 | Te same cztery | 8 z sygnałem. Test Airwindows dotyczy algorytmu Galactic |
| [Efekty wokalne](../tests/lab/voice.py) | QPitch, This Is The Voice, ADT | ZL Spectrum Equalizer, TAL-Vocoder-2 | 5 z sygnałem. Vocoder korzysta z nośnika na drugiej ścieżce przez sidechain |

### Ograniczenia i powtarzalność

- **Cardinal Synth** w VST3 odtworzył 220 i 440 Hz. W lokalnym układzie pakietów KXStudio CLAP nie znalazł manifestów. Skan i zapis przeszły, ale ścieżka była cicha.
- **Shortcircuit XT** w CLAP zagrał 330 i 660 Hz dopiero po wstawieniu strefy WAV do stanu wtyczki w testowym projekcie poza MCP. W VST3 ta sama próba dała ciszę mimo zapisu strefy i dodatkowego zsumowania 15 wyjść. Przyczyna pozostaje nieustalona. `load_sample` obsługuje wbudowane samplery. **sfizz** w CLAP załadował własny plik SFZ przez `SFZ_PATH` i `load_preset`, a w VST3 sprawdzono brzmienie domyślne.
- **ZL Limiter** po zmianie samego `Output Ceiling` odtworzył identyczne próbki. Łączna zmiana `Input Gain` i `Output Ceiling` w 0.1.1 oraz 0.1.0 sporadycznie zmieniała pierwsze 250 ms, maksymalnie o 0,074516 pełnej skali. W ostatnich sześciu próbach z raportu ten błąd nie wystąpił.
- **TAL-Reverb-4** w krótkiej próbie z Surge XT zmieniał przebieg również pomiędzy renderami bez ponownego otwierania. Przy `Modulation Depth` równym 0 też zaobserwowano różnicę. **Tape Echo 2** potrafił pozostawić małą różnicę. W `chain` pole `relative_recall_delta` oznacza RMS różnicy podzielony przez RMS sygnału przed otwarciem. `relative_repeat_delta` opisuje ponowny render bez wczytywania projektu. Wartość 0 oznacza zgodność próbek w danym pomiarze.
- **Airwindows Galactic** przy `Detune=0` różnił się najwyżej o jeden krok 16-bitowego PCM. Przy domyślnej wartości 0,5 przebieg zmienił się pomimo zachowania ustawień. **This Is The Voice** po otwarciu wykazał różnicę RMS równą 0,16% RMS sygnału.
- **TAL-Vocoder-2** w próbie VST3 bez chorusa zamilkł po odłączeniu nośnika. W dodatkowej próbie CLAP zmieniał brzmienie po zapisie, zwłaszcza z chorusem. **QPitch** przy zmianie skali zgłaszał ostrzeżenia CLAP. Na innej melodii przy ustawieniach domyślnych wystąpił błąd Rubber Band. Próby dodatkowe nie wchodzą do liczby 28.

Plik `voice-demo.wav` zawiera po cztery sekundy każdej wersji przy −19 LUFS. Od początku słychać surowe samogłoski, od 4 s QPitch, od 8 s ZL Spectrum Equalizer, od 12 s This Is The Voice, od 16 s ADT i od 20 s TAL-Vocoder-2. QPitch przesunął pierwszy ton z 200,3 do 195,9 Hz. ZL Spectrum Equalizer osłabił pierwsze „s” o 13 dB w paśmie 5–9 kHz.

## Błąd wykryty podczas produkcji

We wcześniejszym miksie „Low Tide Radio” pojedyncza ramka FLAC miała 199 811 820 bajtów. Dekoder pomijał 4096 próbek na kanał. Weryfikacja odrzuciła plik z kodem 30. Po [poprawce](../src/export.rs) koder sprawdza długość przed zapisem i dla zbyt kosztownej ramki wyłącza predykcję. Największa ramka w powtórzonym teście miała 24 587 bajtów. FFmpeg odczytał wszystkie 3 840 000 ramek stereo, identyczne z oczekiwanym PCM 24-bit po ditheringu. Ponowne zakodowanie czterech końcowych masterów zachowało wszystkie próbki. Test regresji generuje krótki impuls szumu, sprawdza kompresję pozostałych ramek i odrzucenie nieprawidłowej sumy kontrolnej. Zmiana dotyczy eksportu z CLI i MCP. Okno Cadenzy korzysta z własnej ścieżki eksportu.

## Jak odtworzyć próby

Wykonuj polecenia z katalogu projektu. Potrzebne są narzędzia z [README](../README.md), Python 3.11 lub nowszy z `venv`, FFmpeg, curl, unzip, dpkg-deb, tar i narzędzia do archiwów xz. Pobieranie wymaga dostępu do serwerów producentów. Skrypty sprawdzają przypięte sumy SHA-256 i umieszczają pliki w `.plugins` i `.local`. Wtyczki wykonują kod natywny. Korzystaj z zaufanych źródeł. Archiwa nightly, Airwindows i pliki TAL mogą zostać wymienione lub wycofane. W takiej sytuacji sprawdź wersję i sumę wydania przed zmianą skryptu.

```sh
./scripts/cargo-linux build --locked --release --all-features
python3 -m venv .local/lab-venv
. .local/lab-venv/bin/activate
python3 -m pip install mcp==1.30.0 numpy scipy soundfile pyloudnorm
python3 tests/lab/sdk_session.py

bash tests/plugins/setup.sh
python3 tests/lab/setup_dexed.py
python3 tests/lab/setup_space.py
bash tests/lab/setup_voice.sh
bash tests/lab/setup_instruments.sh
python3 tests/lab/zl_fire.py --setup
python3 tests/lab/color.py --setup
python3 tests/lab/chain.py
python3 tests/lab/voice.py
python3 tests/lab/instruments.py
```

Ponowny pomiar na zainstalowanych plikach wymaga tylko pięciu ostatnich skryptów Python bez `--setup`. Skrypt instrumentów zapisuje znane przypadki `silent` i `partial` w raporcie. Kod wyjścia 0 potwierdza zakończenie pomiarów, a wynik dźwiękowy sprawdzisz w `dist/lab/instruments.json`.

```sh
python3 examples/lab/neon_relay.py
python3 examples/lab/glass_orchard.py
python3 examples/lab/low_tide.py
python3 examples/lab/prad.py
python3 tests/lab/reopen.py dist/lab/neon_relay dist/lab/glass_orchard dist/lab/low_tide dist/lab/prad
```

Generatory wymagają pustych katalogów wyjściowych. Przy ponownej produkcji wybierz nową ścieżkę przez `--out` i podaj tę samą ścieżkę skryptowi `reopen.py`. Wygenerowane nagrania, archiwa i pliki wtyczek pozostają poza Git.
