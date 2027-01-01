# Wydania Agent DAW

[Workflow Release](../.github/workflows/release.yml) kompiluje program raz na każdą architekturę. Ręczne uruchomienie `signed` tworzy i podpisuje gotowe pliki. Tag uruchamia na Linuksie sprawdzenie i publikację tych samych plików. **Przed zatwierdzeniem środowisk sprawdź SHA i wykonywane skrypty.** Chroń zmiany workflow na `main` i ogranicz tworzenie, przenoszenie oraz usuwanie tagów `agent-daw-v*` do osób wydających program.

| Uruchomienie Release | Podpisy | Wynik |
| --- | --- | --- |
| Ręczne `preview`, dowolna gałąź | Windows bez podpisu, macOS ad hoc | Artefakty testowe `-dev.<sha>` |
| Ręczne `signed` na `main` | Produkcyjne, po akceptacji trzech środowisk | Komplet paczek z końcowym numerem wersji, bez publikacji |
| Wypchnięcie tagu `agent-daw-v<wersja>` | Ponowna weryfikacja podpisu manifestu | GitHub Releases, dla wersji z przyrostkiem jako prerelease |

## Kolejne wydanie

1. Ustaw nową wersję w sekcji `[package]` głównego `Cargo.toml`, zaktualizuj `Cargo.lock` i przygotuj opis w `docs/releases/<wersja>.md`. Po scaleniu do `main` od razu wybierz **Actions → Release → Run workflow → main → signed**. Z terminala użyj `gh workflow run release.yml -R itsoltech/agent-daw --ref main -f mode=signed`.
2. Kompilacja i testy paczek mogą trwać równolegle z CI. Zadanie `check-ci` czeka do 90 minut na udany przebieg CI wywołany przez push na ten sam commit. Po nim zatwierdź `release-windows` i `release-macos`. Gdy oba zadania sprawdzą podpisane paczki, `checksums` przygotuje manifest. Zatwierdź wtedy `release-updates`.
3. Po sukcesie sprawdź artefakty `agent-daw-*` z tego przebiegu. Są to pliki przeznaczone do publikacji. Artefakty publicznego repozytorium mogą pobierać zalogowani użytkownicy. Pośrednie `inputs-*` są przechowywane przez jeden dzień.
4. Upewnij się, że `main` nadal wskazuje sprawdzony commit. Utwórz na nim i wypchnij tylko nowy tag, np. `agent-daw-v1.2.3` dla wersji `1.2.3`. Tagi `v0.1.0` i `v0.2.0` należą do historii projektu Cadenza. Nie przesuwaj opublikowanych tagów.

## Testy podczas kompilacji

Zadanie `build` uruchamia CLI i edytor z rozpakowanych archiwów Linuksa i Windows oraz z obrazu DMG podpisanego ad hoc. Testy odbywają się na maszynach kompilujących, bez dostępu do certyfikatów. Błąd zatrzymuje wydanie przed podpisywaniem.

W trybie `preview` testowane paczki trafiają bezpośrednio do artefaktów. W trybie `signed` Windows i macOS przekazują do podpisania wyłącznie oryginalne pliki wykonywalne. Zadania podpisujące sprawdzają docelowe paczki przed wysłaniem. Program nie jest ponownie uruchamiany po podpisaniu. Dzięki temu wydanie nie czeka na kolejne maszyny Windows i macOS.

## Pierwsze uruchomienie

1. W [Settings → Environments](https://github.com/itsoltech/agent-daw/settings/environments) skonfiguruj `release-windows`, `release-macos` i `release-updates`. Ustaw wymagane zatwierdzenie przez osobę odpowiedzialną za wydanie i zezwól na podpisywanie na gałęzi `main`. Każde środowisko ma własne sekrety. Sprawdź reguły również po przeniesieniu repozytorium.
2. Ustaw dane usług i podpisywania aktualizacji według instrukcji poniżej. Nie zapisuj plików prywatnych w repozytorium ani w cache Actions.
3. Wykonaj podpisaną próbę według procedury powyżej. Jeśli brakuje uprawnień, certyfikatu lub poświadczenia Apple, popraw konfigurację i ponów próbę.
4. Sprawdź instalację na czystym Windows i macOS, z plikami pobranymi z sieci. Podpis potwierdza wydawcę i integralność. SmartScreen bierze pod uwagę także reputację pliku, a Gatekeeper i zasady firmowe mogą nadal wymagać potwierdzenia.

## Windows

[Szablon Azure Resource Manager](../packaging/windows/azure.json) jest przeznaczony dla **itsoltech/agent-daw**. Przed użyciem sprawdź aktualny identyfikator OIDC poleceniem `gh api repos/itsoltech/agent-daw/actions/oidc/customization/sub`. W tym repozytorium GitHub używa niezmiennych identyfikatorów właściciela i repozytorium.

- Wystawcą jest `https://token.actions.githubusercontent.com`, a odbiorcą `api://AzureADTokenExchange`.
- Wymagany subject to `repo:itsoltech@132451117/agent-daw@1519193497:environment:release-windows`.
- W Azure otwórz wdrożenie szablonu niestandardowego w grupie istniejącego konta Artifact Signing. Wybierz wdrożenie przyrostowe. Ustaw `signingAccount` i `certificateProfile` na nazwy konta oraz aktywnego profilu **Public Trust**. Przy pierwszym wdrożeniu nazwa tożsamości `agent-daw-signer` powinna być wolna.
- Szablon tworzy dedykowaną tożsamość zarządzaną, powiązanie OIDC oraz rolę **Artifact Signing Certificate Profile Signer** tylko na tym profilu. Nie potrzebuje hasła aplikacji. Nie przyznawaj roli na całej subskrypcji.

| Sekret środowiska `release-windows` | Wartość |
| --- | --- |
| `AZURE_CLIENT_ID` | Wynik `clientId` wdrożenia tożsamości |
| `AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID` | Identyfikatory dzierżawy i subskrypcji |
| `AZURE_SIGNING_ENDPOINT` | Regionalny Account URI z przeglądu konta Azure |
| `AZURE_SIGNING_ACCOUNT`, `AZURE_CERTIFICATE_PROFILE` | Nazwy konta i profilu |
| `WINDOWS_PUBLISHER` | Dokładny tekst pola CN certyfikatu bez prefiksu `CN=` |

Tylko zadanie Windows może pobrać token OIDC. Podpisuje oba programy przed utworzeniem ZIP i instalatora Inno Setup, a potem sam instalator. Weryfikacja obejmuje zaufanie Windows, nazwę wydawcy, znaczniki czasu RFC 3161 oraz zgodność obu programów z zawartością ZIP.

## macOS

W `release-macos` ustaw `MACOS_TEAM_ID` z Apple Developer oraz `APPLE_API_ISSUER_ID` i `APPLE_API_KEY_ID` z [App Store Connect → Users and Access → Integrations → Team Keys](https://appstoreconnect.apple.com/access/integrations/api). Użyj osobnego klucza z rolą Developer. Plik `.p8` można pobrać tylko raz. Zabezpiecz kopię w firmowym magazynie sekretów.

W Dostępie do pęku kluczy na Macu wybierz **Moje certyfikaty → Developer ID Application** z przypisanym kluczem prywatnym. Wyeksportuj tę jedną tożsamość jako chroniony hasłem plik `.p12`. Sam plik `.cer` z portalu Apple nie zawiera klucza prywatnego.

W zaufanym terminalu, z zalogowanym GitHub CLI uprawnionym do zarządzania sekretami tego repozytorium, uruchom z katalogu projektu poniższe polecenie. Użyj rzeczywistych ścieżek do obu plików.

```sh
python3 packaging/apple-signing-input.py "/ścieżka/Developer ID.p12" "/ścieżka/AuthKey_ID.p8"
```

Skrypt wymaga Pythona 3.9 lub nowszego i OpenSSL. Sprawdza format plików i prosi o hasło w terminalu. Nadpisuje tylko `MACOS_CERTIFICATE_P12_BASE64`, `MACOS_CERTIFICATE_PASSWORD` i `APPLE_API_KEY_P8_BASE64` bezpośrednio przez `gh secret set`. GitHub CLI szyfruje wartości lokalnie. Sprawdź kompletność wszystkich sześciu nazw po zakończeniu, zwłaszcza jeśli operacja została przerwana. Dopiero podpisana próba sprawdza zgodność z identyfikatorami Apple.

Zadanie macOS importuje certyfikat do tymczasowego pęku kluczy. Podpisuje oba programy z hardened runtime, znacznikiem czasu i uprawnieniami do wejścia audio oraz ładowania zewnętrznych wtyczek. Apple sprawdza aplikację i DMG oddzielnie. Po akceptacji każdego zgłoszenia workflow dołącza potwierdzenie i weryfikuje je. Na koniec sprawdza Gatekeeper i obie architektury.

## Podpis aktualizacji

Po weryfikacji paczek osobne zadanie `sign-updates` podpisuje dokładne bajty `SHA256SUMS` kluczem Ed25519. Plik `SHA256SUMS.sig` zawiera podpis zakodowany w Base64. Klucz publiczny [update-public.pem](../packaging/update-public.pem) jest częścią programu. Sekret `UPDATE_SIGNING_KEY` w chronionym środowisku `release-updates` zawiera klucz prywatny PKCS#8 DER zakodowany w Base64. GitHub nie umożliwia odczytu wartości sekretu w ustawieniach.

Zachowaj dostęp do tego środowiska. Rotację klucza zaplanuj przed usunięciem dotychczasowego sekretu. Wydaj wersję przejściową z nowym kluczem publicznym, podpisaną jeszcze starym kluczem, i uwzględnij użytkowników pomijających wersje. Po utracie klucza wcześniejsze instalacje będą wymagać ręcznej aktualizacji.

Do niezależnej kontroli na Linuksie z OpenSSL 3 użyj klucza publicznego z zaufanej kopii źródeł i plików z tego samego wydania.

```sh
openssl base64 -d -A -in SHA256SUMS.sig | openssl pkeyutl -verify -rawin -pubin -inkey packaging/update-public.pem -sigfile /dev/stdin -in SHA256SUMS
sha256sum --strict -c SHA256SUMS
```

## Kontrola przed publikacją

Tag korzysta z pełnego CI na `main` oraz najnowszej udanej podpisanej próby na tym samym SHA. Zadanie `plan` ustala identyfikator przebiegu i pięciu artefaktów. Zadanie `publish` pobiera dokładnie ten zestaw. Przed publikacją ponownie sprawdza tag, `main`, CI, identyfikatory, podpis Ed25519, osiem sum SHA-256 i commit zapisany w archiwum źródeł. Tylko to zadanie może pisać do zawartości repozytorium. Do lokalnej kontroli sum użyj `shasum -a 256 -c SHA256SUMS`.

## Wznawianie

- Jeśli GitHub nie przydzieli maszyny macOS, [osobny workflow](../.github/workflows/retry-macos.yml) może ponowić zadanie po pierwszej i drugiej próbie bieżącego `main`. Wymaga jednoznacznego komunikatu GitHuba, braku uruchomionych kroków i braku innych błędów. Uprawnienie `actions: write` służy wyłącznie do ponowienia wskazanego zadania wraz z zależnymi. Nadal obowiązują zatwierdzenia środowisk.
- Jeżeli automatyczne wznowienie nie wystarczy, ponów konkretne zadanie przez `gh run rerun -R itsoltech/agent-daw --job <ID>`. Po naprawieniu CI dla tego samego SHA można ponowić `check-ci` bez ponownej kompilacji paczek.
- Brak, wygaśnięcie lub zmiana artefaktów zatrzyma publikację. Przy niezmienionym `main` i jeszcze nieopublikowanej wersji przygotuj nowy przebieg `signed` i ponów przebieg dla tagu od zadania `plan`. Samo `preview` nie dopuszcza do publikacji.
