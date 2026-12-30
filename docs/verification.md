# Weryfikacja Agent DAW 0.1.0

Testy z 30 grudnia 2026 r. przeprowadzono na Ubuntu 24.04 x86-64, Intel Core i5-13500, Rust 1.100.0. Program korzysta z Cadenzy 0.3.3 z rewizji `6bd80233c20482eba53167233f065039ea42fc36`. Pomiary dźwięku dotyczą wyeksportowanych plików.

## Kryteria odbioru

| Próba | Wynik |
|---|---|
| Produkcja bez GUI w jednej sesji | 10/10 etapów „Midnight”, zapis projektu, niezerowy miks i cztery osobne ścieżki |
| Brak wymaganej wtyczki | 0 niekompletnych eksportów w teście. Brak każdej wtyczki osobno blokował walidację, miks i stemy z kodem 21 |
| Awaria CLAP w czasie renderowania | Po przerwaniu procesu wtyczki sygnałem SIGABRT wszystkie trzy operacje zwróciły 22. Plik użytkownika pozostał nienaruszony |
| Trwałość referencji | 0 błędnych przypisań w testach zmiany kolejności, usuwania, ponownego odczytu, kopiowania i cofania |
| Błąd transakcji | We wszystkich próbach wycofano zmiany. Przy ośmiu rywalizujących zapisach na tej samej rewizji zaakceptowano jeden |
| Głośność „Night Ferry” | −14,00 LUFS w programie, −14,0 LUFS w FFmpeg. Różnica po zaokrągleniu 0,0 LU przy celu ≤ 0,2 LU |
| True peak „Night Ferry” | −1,76 dBTP w programie, −1,8 dBTP w FFmpeg. Różnica około 0,04 dB przy celu ≤ 0,3 dB |
| Odczyt 24 ścieżek i potwierdzenie zmiany | 604 i 17 tokenów przy limitach 800 i 40. Użyto `o200k_base` na zwykłym wyjściu CLI |

W pełnym przebiegu przeszło **51 testów modułów i 8 integracyjnych Rust**, w tym test rzeczywistej awarii CLAP. Przeszły też dwa testy produkcji w Pythonie, formatowanie i Clippy. Test MCP uruchomił osobny proces przez stdio i sprawdził wspólny stan z CLI. Przy ponowieniu zatwierdzonego żądania z tym samym identyfikatorem serwer odtwarza odpowiedź.

## Co słychać na wyjściu

**[Night Ferry](../examples/README.md)** to 34 takty w tempie 100 BPM, 750 nut, pięć partii instrumentalnych, bębny audio i powrót pogłosu. Master z dodatkowym taktem wybrzmienia trwa 84 s. Powstały stereo WAV 48 kHz / 24 bity i siedem osobnych plików. Pomiar wykazał zero przesterowanych próbek. FFmpeg wskazał LRA 7,9 LU. Porównanie zdekodowanego PCM wersji FLAC i WAV potwierdziło identyczność. Test krótkiej wersji odtworzył ten sam PCM po przeniesieniu i otwarciu projektu w nowej sesji.

**[Midnight](../tests/scenarios/midnight.py)** korzysta z trzech syntetycznych wejść WAV i autentycznych wtyczek. Test tworzy projekt, importuje audio, dodaje Surge XT CLAP, nuty, kwantyzację i połączony klip. Następnie ustawia próg LSP Compressor Stereo VST3, automatykę, panoramę, wysyłkę i pogłos. Wykonuje analizę, zatwierdza plan i ponownie mierzy wynik przed eksportem.

| Etap | Głośność zintegrowana | True peak | Przesterowane próbki |
|---|---:|---:|---:|
| Miks początkowy | −22,55 LUFS | −5,56 dBTP | 0 |
| Zmiana poziomu do granicy zapasu | −18,01 LUFS | −1,02 dBTP | 0 |
| Osobny master FLAC 24-bit z limiterem | −14,01 LUFS | −1,18 dBTP | 0 |

Ograniczenie szczytów pozwoliło osiągnąć cel −14 LUFS. Zmianę masteringu cofnięto jednym `undo`. Sama zmiana głośności pozostawiła trzy ostrzeżenia i dwie pary maskujących się ścieżek. Wnioski o barwie, dynamice i aranżacji wymagają odsłuchu.

**[Tor CLAP → VST3](../tests/plugins/README.md)** sprawdzono również na jednej ścieżce. Surge XT 1.4.2 grał przez LSP Delay Compensator Stereo 1.2.38 z zerowym opóźnieniem. Dla nastawy −6,0206 dB RMS spadł z 0,0697159 do 0,0344923. Stosunek 0,494755 daje −6,1122 dB, w granicach tolerancji ±0,10 dB. Porównano próbki po obejściu efektu, otwarciu projektu i eksporcie ścieżki. Test wymusza reset fazy oscylatora. Przy swobodnej fazie kolejne rendery mogą się różnić. Dlatego przy aktywnych wtyczkach program sprawdza podgląd ponownie podczas zatwierdzania planu i mierzy gotowy plik podczas eksportu.

## Edytor i nagrywanie

- W Xvfb otwarto projekt w natywnym oknie Cadenzy, włączono wyciszenie i zapisano kopię przez Ctrl+S. Po zamknięciu CLI pokazało zmianę jako rewizję 89. `undo` przywróciło poprzedni stan w rewizji 90. Osobny test odrzucił scalanie przy konflikcie rewizji.
- Na prywatnym wirtualnym urządzeniu PulseAudio przez ALSA nagrano 3 s sygnału 440 Hz, mono, 48 kHz. Wyrenderowano 144 000 ramek stereo i odtworzono sekundę nagrania. `record` i `play` zgłosiły po 0 przerw w strumieniu. Testy silnika użyły także wirtualnej kolejki MIDI.
- **Nie sprawdzono fizycznego interfejsu ani klawiatury MIDI.** Na docelowym sprzęcie trzeba ocenić opóźnienie, odsłuch i stabilność pod obciążeniem. CLI nagrywa jedną ścieżkę na polecenie i wymaga czasu trwania.
- Kontrola kompletności i szczytów dotyczy `render` i `export stems` w CLI oraz MCP. Okno Cadenzy ma własny eksport, który może pominąć niedostępną wtyczkę. Do końcowego eksportu z projektu edytowanego w oknie użyj [procedury z README](../README.md).

## Czas pracy

[Surowe pomiary](benchmarks-linux.jsonl) obejmują uruchomienie procesu, dostęp do SQLite i wypisanie wyniku. Każda ścieżka gra jedną nutę wbudowanym `poly_synth` przez 30 s przy 48 kHz bez efektów. Każdy odczyt i edycję powtórzono 30 razy. Pozostałe kolumny w tabeli to pojedyncze pomiary. Wszystkie czasy podano w milisekundach.

| Ścieżki | Odczyt P50 | Edycja P50 | Render WAV | Pierwsza analiza | Analiza z pamięci |
|---:|---:|---:|---:|---:|---:|
| 8 | 5,19 | 27,68 | 2565 | 2693 | 7,71 |
| 24 | 5,06 | 30,47 | 5274 | 11299 | 7,18 |
| 64 | 5,77 | 35,11 | 14149 | 25192 | 9,41 |
| 128 | 5,41 | 31,96 | 18853 | 27221 | 6,75 |

Osobna seria 30 renderów ośmiu ścieżek dała P50 1499 ms, P95 2541 ms i P99 2617 ms. Skrypt sprawdza częstotliwość, liczbę kanałów, długość i obecność sygnału w pierwszej sekundzie. Pole `max_child_rss_kib_so_far` jest dotychczasowym maksimum pamięci procesu potomnego. Komputer był współdzielony, a część testów pokrywała się z kompilacją. Wyniki nie opisują opóźnienia sterownika audio. Pełne porównanie czterech silników, pozostałych długości, buforów i konfiguracji efektów pozostaje badaniem do przeprowadzenia.

## Powtórzenie prób

Uruchom w katalogu źródłowym na Linuksie. Przygotowanie systemu opisuje [README](../README.md). Podstawowy przebieg pomija celowo wywoływaną awarię wtyczki.

```sh
cargo fmt -p agent-daw --check
./scripts/cargo-linux build --locked --release --all-features
./scripts/cargo-linux clippy --locked --all-features --all-targets -- -D warnings
./scripts/cargo-linux test --locked --all-features
export AGENT_DAW_BIN="$PWD/target/release/agent-daw"
python3 tests/production/test_night_ferry.py
python3 examples/night_ferry.py --bin "$AGENT_DAW_BIN" --out .local/verification
ffmpeg -hide_banner -i ".local/verification/Night Ferry.wav" -af ebur128=peak=true -f null -
```

Wskaż nowy katalog dla kolejnej produkcji. Do próby awarii zbuduj `clap_crash` według [instrukcji eksportu](export.md#testy). Skrypt `setup.sh` pobiera zewnętrzne wtyczki i sprawdza ich sumy.

```sh
export AGENT_DAW_CRASH_CLAP="$PWD/target/export-fixture/debug/examples/libclap_crash.so"
./scripts/cargo-linux test --locked --all-features -- --include-ignored
tests/plugins/setup.sh
python3 tests/plugins/critical.py --binary "$AGENT_DAW_BIN"
python3 tests/scenarios/midnight.py
```

Opcja `--tokens` wymaga pakietu Python `tiktoken`. Bez tej opcji można powtórzyć pomiary czasów bez dodatkowych modułów.

```sh
python3 benches/cli.py --tokens
python3 benches/cli.py --tracks 8 --renders 30 --tokens
```
