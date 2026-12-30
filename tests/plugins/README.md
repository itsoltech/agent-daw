# Test toru Surge XT CLAP → LSP VST3

Test uruchamia prawdziwe wtyczki przez CLI. Wymaga Linuksa x86_64 z glibc, Pythona 3.10+ bez dodatkowych pakietów, Bash, curl, GNU tar, sha256sum, dpkg-deb i ldd. Do rozpakowania LSP służy 7zz lub 7z. Jeśli ich brakuje, skrypt rozpakowuje lokalnie [7zip z Ubuntu 24.04](https://archive.ubuntu.com/ubuntu/pool/universe/7/7zip/).

Uruchom w katalogu repozytorium po przygotowaniu zależności kompilacji DAW.

```bash
cargo build --locked
tests/plugins/setup.sh
python3 tests/plugins/critical.py
```

Opcja `--binary target/release/agent-daw` wybiera inną kompilację. Opcja `--keep` zachowuje katalog testu z projektem, WAV-ami, lokalnymi kopiami wtyczek i dwiema bazami sesji. Domyślnie test usuwa ten katalog po zakończeniu.

## Pliki i wymagania

Skrypt pobiera [Surge XT 1.4.2](https://github.com/surge-synthesizer/surge/releases/tag/v1.4.2) oraz [LSP 1.2.38](https://github.com/lsp-plugins/lsp-plugins/releases/tag/1.2.38) z oficjalnych wydań. Sprawdza SHA-256 archiwów przed rozpakowaniem oraz sumy plików wtyczek przed użyciem. Całość trafia do ignorowanego przez Git katalogu `.plugins/`. Pierwszy przebieg pobiera około 355 MB. Zarezerwuj około 1,2 GB miejsca. Kolejne uruchomienia korzystają z lokalnych archiwów. Skrypt nie wymaga roota.

Test usuwa z otoczenia procesów zmienne `DISPLAY` i `WAYLAND_DISPLAY`. Biblioteki współdzielone dołączane przez wtyczki, m.in. libX11, libXrandr, libGL, libsndfile, libcairo, libfontconfig i libfreetype, muszą być dostępne również bez serwera graficznego. Skrypt zgłasza brakujące biblioteki przez `ldd`. Przy błędzie sumy kontrolnej odłóż wskazany plik lub cały uszkodzony pakiet `.vst3` poza `.plugins/` i powtórz przygotowanie. Niedostępny plik, brak wymaganej wtyczki lub błąd skanera kończą próbę błędem.

## Co mierzy test

1. Skanuje prywatne kopie dwóch wtyczek i wybiera je według formatu, roli i identyfikatora. Projekt zawiera cztery nuty MIDI na ścieżce Surge XT. Osobna ścieżka audio odtwarza ton 440 Hz od piątej sekundy. Włączenie `A Osc 1 Retrigger` w Surge stabilizuje fazę oscylatora.
2. Renderuje stereo WAV PCM 16 bitów przy 48 kHz bez ditheringu i normalizacji. Mierzy RMS pierwszych czterech sekund bezpośrednio z próbek obu kanałów. W tym przedziale gra wyłącznie instrument.
3. Na tej samej ścieżce dodaje LSP Delay Compensator Stereo z zerowym opóźnieniem. Ustawia `Output gain` na −6,0206 dB, sprawdza wartość liniową 0,5 w projekcie i zmianę RMS w granicach ±0,10 dB. Host VST3 w [przypiętej wersji Cadenza](https://github.com/Pep3M/cadenza/blob/6bd80233c20482eba53167233f065039ea42fc36/crates/plugin-host/src/vst3/rt.rs#L381-L399) interpoluje nieliniową krzywą parametru z 33 punktów. Dlatego rzeczywisty stosunek RMS może nieco odbiegać od 0,5. Test wypisuje zmierzone wartości.
4. Porównuje bypass z sygnałem wejściowym. Sprawdza stan obu urządzeń w pliku `.cdz`, ponownie otwiera go z nowym `AGENT_DAW_HOME` i porównuje wynik z pierwszym renderem po obróbce. Eksportuje obie ścieżki i sprawdza ich zawartość. Dla bypassu, ponownego otwarcia i ścieżki instrumentu dopuszcza zmianę poziomu o 0,01 dB. We wszystkich porównaniach RMS różnicy po wyrównaniu poziomów musi być mniejszy niż 0,1% RMS sygnału badanego.
5. Osobno ukrywa lokalną kopię każdej wtyczki, pozostawiając wpis w pamięci skanera. Walidacja, render i eksport ścieżek muszą zwrócić kod 21, a pliki docelowe nie mogą powstać.

## Pomiar kontrolny

30 grudnia 2026 r. na Ubuntu 24.04 x86_64 kompilacja debug dała RMS **0,0697159 przed efektem i 0,0344923 po nim**. Stosunek 0,4947550 odpowiada −6,11220 dB, czyli o 0,09160 dB poniżej nastawy. Pliki WAV z bypassem i bez efektu były identyczne bajt po bajcie. To samo dotyczyło miksu po obróbce przed zapisem i po otwarciu projektu. Test wyeksportował obie ścieżki, a po ukryciu każdej z wtyczek potwierdził odrzucenie wszystkich trzech operacji z kodem 21.
