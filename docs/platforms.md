# Agent DAW na trzech systemach

Pobierz pliki z [wydań Agent DAW](https://github.com/itsoltech/agent-daw/releases/latest). [Publikacja](releases.md) wymaga tagu zgodnego z wersją pakietu `agent-daw`, pomyślnego CI dla bieżącego commitu na `main` i zatwierdzenia trzech środowisk podpisujących. Paczki powstają podczas podpisanej próby w [GitHub Actions](https://github.com/itsoltech/agent-daw/actions/workflows/release.yml). Tag publikuje te same pliki po sprawdzeniu podpisu i sum.

## Wybór paczki

| System | Pakiet | Jak otworzyć |
| --- | --- | --- |
| Linux x86-64 | `linux-x86_64.tar.gz` lub `.AppImage` | Uruchom `./agent-daw-gui` z rozpakowanego folderu. Dla AppImage nadaj prawo wykonania przez `chmod +x` i otwórz plik. Parametr `--cli` przełącza go na polecenia terminala. |
| Windows 10/11 x64 | `windows-x86_64-setup.exe` lub `.zip` | Uruchom instalator albo rozpakuj cały ZIP i otwórz `agent-daw-gui.exe`. |
| macOS 11 lub nowszy | `macos-universal.dmg` | Przeciągnij Agent DAW do Applications. Pakiet zawiera kod dla Apple Silicon i procesorów Intel. |

Na Linuksie środowiskiem budowania jest Ubuntu 24.04. Edytor wymaga sterownika GPU obsługiwanego przez wgpu. Na Ubuntu dla X11 i XWayland zainstaluj `libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2` oraz `libvulkan1` z odpowiednim sterownikiem, np. `mesa-vulkan-drivers` dla kart obsługiwanych przez Mesa. Okna wtyczek wymagają X11 lub XWayland. AppImage może wymagać FUSE. W razie problemu użyj archiwum tar.gz.

W trybie `preview` Windows otrzymuje pliki bez podpisu, a macOS z podpisem ad hoc. System może wyświetlić ostrzeżenie lub zablokować plik. Wydania wymagają podpisów Authenticode dla obu programów i instalatora Windows oraz podpisów Developer ID i notaryzacji dla aplikacji i obrazu DMG. Sprawdź pochodzenie i sumę SHA-256 przed instalacją.

Skrypty `sh install.sh` oraz `.\install.ps1` pobierają paczki z wydań itsoltech/agent-daw i sprawdzają je względem `SHA256SUMS`. Do odinstalowania użyj odpowiednio `sh install.sh --uninstall` lub `.\install.ps1 -Uninstall`. Dla instalacji wykonanej przez instalator EXE użyj ustawień aplikacji w Windows. Skrypty odmawiają usuwania instalacji ze zmodyfikowanymi plikami. Przechowuj projekty we własnym katalogu.

## Aktualizacje

Wersję testową 0.1.0 zastąp ręcznie. Od 0.2.0 użyj **Help → Check for updates…**. Opcjonalne sprawdzanie przy starcie jest domyślnie wyłączone. Po włączeniu aplikacja pyta GitHub o najnowszą stabilną wersję najwyżej raz dziennie. Zapytanie zawiera wersję aplikacji, bez danych projektu. Aktualizator rozpoznaje wyłącznie wydania Agent DAW z tagami `agent-daw-vX.Y.Z`.

1. Przeczytaj opis i wybierz **Download update**. Pobieranie możesz przerwać. Aplikacja sprawdzi podpis Ed25519 pliku `SHA256SUMS` i sumę pobranej paczki.
2. Zakończ nagrywanie i inne aktywne zadania. Wybierz **Install and restart**. Jeśli projekt zawiera niezapisane zmiany, edytor zapyta o ich zapis. **Later** odkłada decyzję. Zwykłe zamknięcie edytora nie zatwierdza instalacji.
3. Agent DAW zamknie edytor, zainstaluje aktualizację i uruchomi się ponownie. Otworzy zapisany projekt albo wróci do aktywnej sesji po pomyślnym scaleniu zmian.

| System | Aktualizacja w bieżącym miejscu | Opcjonalna kopia osobista |
| --- | --- | --- |
| Windows | Instalator EXE zachowuje katalog i zakres instalacji. System może poprosić o zgodę administratora dla instalacji wspólnej. Aktualizator sprawdza podpisy Authenticode. Instalacje z `install.ps1` i kopie osobiste aktualizuje z ZIP. | `%LOCALAPPDATA%\Agent DAW Portable` |
| Linux | Aktualizator wymienia plik AppImage lub katalog zarządzany przez `install.sh`. Zachowuje tryb uruchamiania AppImage bez FUSE. | `~/Applications/Agent DAW.AppImage` |
| macOS | Aktualizator montuje obraz DMG w tle, sprawdza Developer ID, notaryzację w Gatekeeper i wersję aplikacji, po czym wymienia cały pakiet `.app`. | `~/Applications/Agent DAW.app` |

Jeśli katalog jest tylko do odczytu albo edytor rozpozna ręcznie rozpakowane wydanie ZIP lub tar.gz, może zaproponować **Install for me and restart**. Przed potwierdzeniem sprawdź ścieżkę w oknie aktualizacji. Oryginał i dotychczasowe skróty zostają na miejscu. Do kolejnych uruchomień przypnij nową kopię. Aktualizator w terminalu nie tworzy osobnej kopii.

Przy tworzeniu kopii osobistej aktualizator odmówi nadpisania zajętej ścieżki. Jeśli jest tam już Twoja kopia Agent DAW, możesz sprawdzić aktualizacje w niej. Na macOS możesz też użyć zweryfikowanego DMG.

Jeśli uruchomienie się nie powiedzie, aktualizator spróbuje przywrócić poprzedni pakiet na macOS i Linuksie oraz poprzednią instalację ZIP na Windows. W przypadku instalacji EXE za wymianę plików odpowiada instalator Windows.

Przy przejściu z wersji 0.5.0 na macOS może być potrzebna ostatnia ręczna instalacja. Starszy aktualizator potrafi odrzucić plik notaryzacji Apple wewnątrz aplikacji.

Kompilacje źródłowe i pakiety z dystrybucji aktualizuj metodą używaną przy instalacji. W przypadku odmowy z powodu zmienionych plików najpierw zachowaj własne dane. Nigdy nie usuwaj zabezpieczeń systemowych, aby wymusić instalację.

W terminalu `agent-daw update` i `agent-daw update --check` sprawdzają wersję. Opcja `--json` daje wynik do skryptu. Aby zaakceptować pobranie i instalację, zamknij edytor i uruchom `agent-daw update --install`. Dla AppImage poprzedź polecenie przełącznikiem `--cli`, np. `./AgentDAW.AppImage --cli update --check`. Operacje aktualizacji są niedostępne przez MCP.

## Uruchamianie i audio

`agent-daw-gui` otwiera okno. Można wskazać pojedynczy plik `.cdz`. Bez ścieżki edytor otwiera kopię aktywnej sesji lub ekran startowy, jeśli sesja jest pusta. Zapisz kopię i zamknij okno, aby przekazać zmiany do sesji. Konflikt rewizji zachowuje plik roboczy. Otwórz go pod ścieżką podaną w komunikacie i zapisz pod własną nazwą.

`agent-daw` uruchamia polecenia terminala. Dla klienta [MCP](session.md#mcp-stdio) wybierz ten plik i argument `mcp`. W systemie Windows oba pliki mają końcówkę `.exe`. W instalacji macOS program terminalowy znajduje się w `/Applications/Agent DAW.app/Contents/MacOS/agent-daw`. Render offline i edycja MIDI przez MCP działają bez fizycznego interfejsu audio.

W **File → Audio Settings → Audio driver** wybierz sterownik, następnie urządzenie, częstotliwość i bufor. **Apply** ponownie otwiera urządzenie. Opcja **Auto** uwzględnia zmienną `AGENT_DAW_AUDIO_HOST`, a w razie jej braku wybiera ALSA, WASAPI albo CoreAudio. Ustawienie z listy ma pierwszeństwo. Włącz wejście do nagrywania i zezwól aplikacji na korzystanie z mikrofonu w ustawieniach prywatności systemu. Na macOS uprawnienia terminala i aplikacji mogą się różnić.

```sh
agent-daw devices --hosts
agent-daw devices --host default
agent-daw project new Szkic
agent-daw record --seconds 8 --name Wokal
agent-daw play
```

Dodatkowe sterowniki są funkcjami kompilacji. Linuksowy proces pakowania włącza JACK. Można korzystać z niego przez serwer JACK albo implementację zgodną z JACK w PipeWire. Standardowa paczka Windows używa WASAPI. [Osobna kompilacja ASIO](live.md) wymaga MSVC, SDK Steinberga i zainstalowanego sterownika producenta. Test wyliczenia hostów nie otwiera interfejsu. Sprawdź odsłuch, nagrywanie i opóźnienie na własnym sprzęcie.

## Przenoszenie utworu

1. Na komputerze źródłowym zapisz projekt we własnym katalogu. Zbierz pliki audio, próbki i nagrania. Pliki w katalogu projektu są zapisywane ze ścieżkami względnymi.
2. Skopiuj cały katalog. Możesz użyć także **File → Export Project Archive…**. Na docelowym komputerze zainstaluj odpowiedniki wtyczek dla jego systemu i architektury. Wtyczki oraz ich zewnętrzne biblioteki i licencje trzeba przenieść osobno.
3. Uruchom skan, otwórz projekt i przejrzyj propozycje zmiany ścieżek do wtyczek. W GUI służy do tego **File → Relink plugins**. Polecenia CLI działają również przez `daw_command` w MCP.

```sh
# Komputer źródłowy
agent-daw project save "Wersja/Wersja.cdz"
agent-daw project collect --dry-run
agent-daw project collect --factory
agent-daw project save
agent-daw project missing

# Komputer docelowy
agent-daw plugin scan
agent-daw project open "Wersja/Wersja.cdz"
agent-daw --json plugin relink
agent-daw plugin relink --apply
agent-daw project save "Wersja/Wersja-lokalna.cdz" --preserve-plugin-state
agent-daw project validate --strict
agent-daw render "Kontrola.wav" --bit-depth 32 --strict
```

Przegląd wskazuje format, identyfikator, ścieżki, zainstalowaną wersję i problemy. Zapis stanu wtyczki może zależeć od jej wersji i producenta. `--preserve-plugin-state` zachowuje zapisane dane bez ponownego uruchamiania wtyczek podczas zapisu. Sprawdź brzmienie po migracji. Dopasowanie wymaga tego samego formatu i identyfikatora oraz zgodnych parametrów i wyjść. Wiele dopasowań pozostawia dotychczasową ścieżkę. Jedno `undo` cofa zastosowane zmiany. Jeżeli brakuje sampli, użyj `project relink KATALOG --dry-run` i zaakceptuj poprawne dopasowania, powtarzając polecenie bez tej flagi.

Obsługiwane formaty to CLAP i VST3. Za okna odpowiadają X11, Win32 i AppKit. Skaner i proces hostujący używają tego samego pliku wykonywalnego co uruchomiona aplikacja. Awaria procesu wtyczki jest izolowana od głównego procesu. Wtyczka nadal działa z uprawnieniami użytkownika. Instaluj wyłącznie zaufane wtyczki. Audio Units, AAX i most do binariów innej architektury pozostają poza zakresem.

## Katalogi i ustawienia

| System | Domyślny katalog pracy CLI i MCP |
| --- | --- |
| Linux | `~/.local/state/agent-daw` |
| Windows | `%LOCALAPPDATA%\agent-daw` |
| macOS | `~/Library/Application Support/agent-daw` |

Kolejność wyboru to `--home`, `AGENT_DAW_HOME`, `XDG_STATE_HOME/agent-daw`, a następnie katalog systemowy. Istniejąca baza `~/.local/state/agent-daw/studio.sqlite3` ma pierwszeństwo przed nowym katalogiem systemowym. Ustawienia edytora pozostają osobne. Zmienna `AGENT_DAW_GUI_STORAGE_DIR` wybiera katalog pliku `app.ron` i wyłącza import ustawień z dawnego edytora. Diagnostyka `AGENT_DAW_GUI_DIAGNOSTICS=1` wypisuje także tytuły okien do stderr i wyłącza komunikaty startowe wymagające potwierdzenia. Tytuły mogą zawierać nazwy projektów.

## Kompilacja i testy

Użyj Rust z rustup. CI sprawdza wersję 1.98.1. Na Ubuntu zainstaluj `build-essential pkg-config libasound2-dev libclang-dev libjack-jackd2-dev`. Na Windows wybierz stabilny toolchain x64 MSVC, Visual Studio Build Tools z C++ i Windows SDK oraz LLVM. Ustaw `LIBCLANG_PATH` na katalog z `libclang.dll`, jeśli kompilator nie wykrywa go automatycznie. Na macOS potrzebne są Xcode Command Line Tools.

```sh
cargo test --locked --release --workspace
cargo build --locked --release --bins -p agent-daw --features desktop,stretch,mp3
python3 tests/platform/smoke.py --bin target/release/agent-daw
python3 tests/platform/gui.py --bin target/release/agent-daw
```

Dla wersji linuksowej z JACK dopisz `,audio-jack` do listy funkcji. Na Windows użyj `python` i dopisz `.exe` do ścieżki. Test GUI na Linuksie potrzebuje Xvfb, xdotool i sterownika Vulkan. Oddzielny test edytorów wtyczek w sesji graficznej Windows lub macOS uruchamia się poleceniem `cargo test --release --locked -p cadenza-plugin-host --test editor_native -- --ignored --nocapture --test-threads=1`.

W sesji graficznej macOS polecenie `cargo test --locked -p cadenza-update launch_services_starts_the_selected_app -- --ignored` sprawdza ponowne uruchomienie przez Launch Services i przekazanie ścieżki projektu. Test tworzy tymczasową aplikację i pozostawia zainstalowaną kopię Agent DAW bez zmian.

Proces pakowania wersji Windows dołącza bibliotekę uruchomieniową MSVC statycznie. Sprawdza zależności obu programów w ZIP-ie za pomocą `dumpbin`. Własna kompilacja z domyślnymi opcjami Rust i niektóre wtyczki mogą wymagać [Microsoft Visual C++ Redistributable x64](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist). Aby odtworzyć kompilację paczki w osobnej sesji PowerShell, użyj poniższych poleceń.

```powershell
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --target x86_64-pc-windows-msvc --release --locked --bins -p agent-daw --features desktop,stretch,mp3
python tests/platform/smoke.py --bin target/x86_64-pc-windows-msvc/release/agent-daw.exe
```

[CI](../.github/workflows/ci.yml) uruchamia testy projektu i integracji, a [proces pakowania](../.github/workflows/release.yml) dodatkowo sprawdza rozpakowane binaria. Polecenia dla każdej platformy są w skryptach [Linux](../packaging/linux/package.sh), [Windows](../packaging/windows/package.ps1) oraz [macOS](../packaging/macos/package.sh). Pakiet macOS wymaga osobnego skompilowania obu programów dla `aarch64-apple-darwin` i `x86_64-apple-darwin`.
