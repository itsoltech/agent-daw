# Wydania Agent DAW

Przed pierwszym wydaniem scal zmiany z nowym [workflow Release](../.github/workflows/release.yml) do `main`. **Nie twórz tagu na starszej wersji workflow.** GitHub uruchamia kod z oznaczonego commitu. Ogranicz tworzenie, przenoszenie i usuwanie tagów `agent-daw-v*` do osób wydających program. Chroń też zmiany workflow i skryptów pakowania na `main`.

| Uruchomienie Release | Podpisy | Publikacja |
| --- | --- | --- |
| Ręczne `preview`, dowolna gałąź | Windows bez podpisu, macOS ad hoc | Tylko artefakty testowe `-dev.<sha>` |
| Ręczne `signed` na `main` | Produkcyjne, po akceptacji | Tylko artefakty próby `-signed.<sha>` |
| Wypchnięcie tagu `agent-daw-v<wersja>` | Produkcyjne, po akceptacji | GitHub Releases, dla wersji z przyrostkiem jako prerelease |

Artefakty publicznego repozytorium mogą być pobrane przez zalogowanych użytkowników. Próba podpisana używa rzeczywistych usług Azure i Apple. Pliki `inputs-*` to pośrednie binaria przechowywane przez jeden dzień. Do testów pobieraj gotowe `agent-daw-*`.

## Pierwsze uruchomienie

1. W [Settings → Environments](https://github.com/itsoltech/agent-daw/settings/environments) skonfiguruj `release-windows`, `release-macos` i `release-updates`. Ustaw wymagane zatwierdzenie przez osobę odpowiedzialną za wydanie i zezwól tylko na gałąź `main` oraz tagi `agent-daw-v*`. Każde środowisko ma własne sekrety. Sprawdź reguły również po przeniesieniu repozytorium.
2. Ustaw dane usług i podpisywania aktualizacji według instrukcji poniżej. Nie zapisuj plików prywatnych w repozytorium ani w cache Actions.
3. Po zielonym CI dla bieżącego commitu na `main` wybierz **Actions → Release → Run workflow → main → signed**. Przed zatwierdzeniem każdego zadania sprawdź SHA i wykonywane skrypty. Jeśli brakuje uprawnień, certyfikatu lub poświadczenia Apple, popraw konfigurację i ponów próbę. Nie ma trybu awaryjnego publikującego paczki bez podpisów.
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

Zadanie macOS importuje certyfikat do tymczasowego pęku kluczy. Podpisuje oba programy z hardened runtime, znacznikiem czasu i uprawnieniami do wejścia audio oraz ładowania zewnętrznych wtyczek. Apple sprawdza aplikację i DMG oddzielnie. Po akceptacji każdego zgłoszenia workflow dołącza potwierdzenie i weryfikuje je. Na koniec sprawdza Gatekeeper i obie architektury. Każda próba używa nowego runnera. Testy uruchamiają binaria na innych maszynach, bez dostępu do danych podpisujących.

## Podpis aktualizacji

Po weryfikacji paczek osobne zadanie `sign-updates` podpisuje dokładne bajty `SHA256SUMS` kluczem Ed25519. Plik `SHA256SUMS.sig` zawiera podpis zakodowany w Base64. Klucz publiczny [update-public.pem](../packaging/update-public.pem) jest częścią programu. Sekret `UPDATE_SIGNING_KEY` w chronionym środowisku `release-updates` zawiera klucz prywatny PKCS#8 DER zakodowany w Base64. GitHub nie umożliwia odczytu wartości sekretu w ustawieniach.

Zachowaj dostęp do tego środowiska. Rotację klucza zaplanuj przed usunięciem dotychczasowego sekretu. Wydaj wersję przejściową z nowym kluczem publicznym, podpisaną jeszcze starym kluczem, i uwzględnij użytkowników pomijających wersje. Po utracie klucza wcześniejsze instalacje będą wymagać ręcznej aktualizacji.

Do niezależnej kontroli na Linuksie z OpenSSL 3 użyj klucza publicznego z zaufanej kopii źródeł i plików z tego samego wydania.

```sh
openssl base64 -d -A -in SHA256SUMS.sig | openssl pkeyutl -verify -rawin -pubin -inkey packaging/update-public.pem -sigfile /dev/stdin -in SHA256SUMS
sha256sum --strict -c SHA256SUMS
```

## Publikacja

Workflow dla tagu wymaga udanej podpisanej próby na tym samym commicie `main`. Sprawdza wyniki podpisywania Windows, macOS i listy sum. Sam podgląd `preview` nie spełnia tego warunku.

Tagi `v0.1.0` i `v0.2.0` należą do historii projektu Cadenza. Własne wydania mają prefiks `agent-daw-v`. Przygotuj opis w `docs/releases/<wersja>.md`. Jeśli go brakuje, GitHub wygeneruje opis ze zmian.

Po udanej próbie upewnij się, że bieżący `main` wskazuje sprawdzony commit, a `[package].version` w głównym `Cargo.toml` odpowiada wersji wydania. Uprawniona osoba wypycha tag np. `agent-daw-v1.2.3` dla wersji `1.2.3` i zatwierdza wszystkie trzy środowiska. Zmiana `main` lub tagu podczas przebiegu blokuje końcową publikację. Nie przesuwaj opublikowanych tagów.

Workflow sprawdza działanie CLI, MCP i GUI na gotowych paczkach. Dla pięciu paczek, archiwum źródeł i dwóch skryptów instalacyjnych tworzy `SHA256SUMS`. Przed publikacją ponownie sprawdza zestaw ośmiu plików, sumy, ich podpis, tag i wynik CI. Tylko zadanie publikujące ma prawo zapisu do repozytorium. Do lokalnej kontroli wszystkich załączników można użyć `shasum -a 256 -c SHA256SUMS`.
