# Humanizacja MIDI i porównanie wykonań

Humanize tworzy dwa warianty wykonania istniejącej partii MIDI. Oryginał pozostaje w projekcie do chwili zatwierdzenia. Profil określa, jak grać daną partię. Ziarno pozwala odtworzyć te same odchylenia. Silnik stosuje reguły muzyczne i działa lokalnie, również na partiach wygenerowanych przez AI. Nie wymaga modelu AI.

![Odsłuch wariantu A w piano roll. Widać ustawienia Boom bap oraz zmiany dynamiki i czasu względem oryginału.](humanize.png)

## Pierwszy odsłuch

Zbuduj program według [README](../README.md). W katalogu repozytorium wykonaj poniższe polecenia. Wybierz pusty katalog dla wyników.

```sh
python3 examples/humanize.py --out .local/kalka
./agent-daw gui .local/kalka/Kalka.cdz
```

[„Kalka”](../examples/humanize.py) to osiem taktów w d-moll przy 94 BPM. Bębny, bas, pianino elektryczne i melodia korzystają z wbudowanych instrumentów. Skrypt zapisuje oryginalny projekt, raport `comparison.json` oraz trzy pliki WAV w `compare/`. Opcja `--project-only` pomija raport i renderowanie.

1. Kliknij dwukrotnie klip **Drums**. W piano roll wybierz **Humanize** obok **Quantize**. Bez zaznaczenia pracujesz na całym widocznym klipie. Jeśli zaznaczysz nuty przed otwarciem okna, możesz przełączać **Selection** i **Whole clip**.
2. Naciśnij **Play** albo spację. W trybie **Song** usłyszysz pętlę w miksie. W trybie **Pattern** gra otwarty klip. Jeśli projekt już grał, zmiany wariantu zachowują bieżącą pozycję. Przy efektach z wejściem MIDI może wystąpić krótka przerwa podczas przeładowania silnika.
3. Przełączaj **Original**, **A** i **B**. Na ścieżce z wbudowaną maszyną perkusyjną lub samplerem perkusyjnym A zaczyna od **Boom bap**. Na pozostałych ścieżkach A zaczyna od **Natural**. B startuje z **Tight**. W „Kalce” posłuchaj relacji werbla i hi-hatu do basu, zwłaszcza w taktach 4 i 8.
4. Przesuń **Amount** i sprawdź różnicę. **Regenerate** zwiększa ziarno o jeden. Zmiana profilu pozostawia ziarno, **Reset** przywraca ustawienia profilu łącznie z ziarnem. Wykres pokazuje do 64 nut w kolejności z oryginału. Najedź na słupek, aby odczytać velocity i przesunięcie.
5. **Apply A** albo **Apply B** zapisuje wybrany wariant. **Ctrl+Z** cofa całość. **Cancel** lub **Esc** zamyka porównanie bez zmiany nut. Ustawienia obu wariantów są tymczasowe. Plik `.cdz` zapisuje zatwierdzone nuty.

Odsłuch w oknie zachowuje poziomy miksu. Wyrównanie głośności dotyczy eksportu porównawczego. Polecenie `gui PLIK.cdz` otwiera plik bezpośrednio. Aby zaimportować pracę z okna do aktywnej sesji CLI/MCP, uruchom `gui` bez ścieżki, zapisz kopię i zamknij okno. Obowiązuje [kontrola rewizji](session.md).

## Profile

| Profil | Co zmienia |
|---|---|
| `natural` | Niewielki rozrzut, akcenty metryczne, wspólne przesunięcie akordu. |
| `boom_bap` | Osobne reguły GM dla stopy 35/36, werbla 38/40 i hi-hatu 42/44/46. Domyślnie chroni początek stopy na pierwszej części taktu, opóźnia werbel o 15 ms i stosuje swing 0,22. |
| `tight` | Małe odchylenia wokół siatki i delikatne akcenty. |
| `bass` | Stabilniejsze wejścia na pulsie, krótsze dźwięki pomiędzy uderzeniami i domyślne przesunięcie o +5 ms. |
| `keys` | Wyróżnienie najwyższego głosu i rozłożenie akordu na 8 ms. |
| `guitar` | Mocniejszy dolny głos, rozłożenie akordu na 28 ms i krótsza artykulacja. |
| `strings` | Narastanie dynamiki do środka taktu i tendencja do wydłużania dźwięków. |
| `melody` | Łuk dynamiki i skrócenie artykulacji pod koniec taktu. |

Są to punkty wyjścia do odsłuchu. Dostosuj je do partii i mapy instrumentu. Na przykład przy innym mapowaniu perkusji numer 38 może uruchamiać inne brzmienie. Aby zobaczyć pełne ustawienia profili, uruchom `./agent-daw --json humanize profiles`. Aktywna sesja nie jest do tego potrzebna.

## CLI

```sh
./agent-daw project open .local/kalka/Kalka.cdz
./agent-daw --json humanize preview @c1 --profile boom_bap --pitch 42 --from 0 --to 4
./agent-daw humanize compare @c1 --profile boom_bap --b-profile tight --b-seed 7 \
  --out .local/kalka/takty-1-4 --start 0 --end 16
./agent-daw --json humanize compare @c1 --profile boom_bap --seed 7 --b-seed 7 \
  --amount 1 --b-amount 0.4 --b-snare-ms 8 --limit 8
```

- `preview` wylicza jeden wariant. `compare` wylicza dwa z tych samych nut. Oba polecenia pozostawiają historię bez zmian. Bez `--out` wystarcza analiza nut.
- `--id @n1 --id @n3`, `--pitch 42` oraz `--from` i `--to` działają łącznie. Zakres dotyczy początków nut w ćwierćnutach od początku klipu. Lewa granica należy do zakresu, prawa jest wyłączona. Pusty wynik zgłasza błąd. Odczytaj referencje z `midi notes list @c1`.
- Bez `--b-profile` B dziedziczy wszystkie parametry A poza ziarnem. Podanie `--b-profile` wczytuje domyślne parametry wybranego profilu. Domyślne ziarno B w obu przypadkach to ziarno A plus jeden. Każdy parametr B można nadpisać przez `--b-…`, np. `--b-timing-ms 2`. Aby porównać tylko jeden parametr, ustaw takie samo ziarno.
- `--offset` i `--limit` dotyczą listy zmian w odpowiedzi. Domyślny limit wynosi 32, dopuszczalny zakres 1–1024. Statystyki i zatwierdzenie obejmują całe wybrane wykonanie.
- `apply` nakłada zmiany na bieżące nuty. Ponowne zastosowanie do już zmienionej partii może pogłębić efekt. Do porównania kolejnych wykonań użyj oryginału lub `undo`.

Poniższy przykład zakłada epokę 1 i rewizję 0. Podstaw wartości z bieżącego podglądu. Możesz również zatwierdzić kilka partii jako jeden krok za pomocą [transakcji](session.md).

```sh
./agent-daw humanize apply @c1 --profile boom_bap --seed 7 --epoch 1 --rev 0
./agent-daw undo
./agent-daw apply --atomic --op "humanize apply @c1 --profile boom_bap" \
  --op "humanize apply @c2 --profile bass" --op "humanize apply @c3 --profile keys"
```

### Parametry i jednostki

| CLI | Zakres | Działanie |
|---|---|---|
| `--seed` | u64, domyślnie 7 | Ziarno odchyleń. |
| `--amount` | 0–1 | Łączna siła. Przy zerze nuty pozostają bez zmian. |
| `--timing-ms` | 0–60 | Maksymalna część losowa przesunięcia w ms. |
| `--velocity` | 0–40 | Maksymalna część losowa w jednostkach velocity MIDI. |
| `--bias-ms` | −80 do +80 | Stałe przesunięcie partii. Wartość ujemna przyspiesza wejście. |
| `--swing` | 0–0,75 | Ułamek połowy szesnastki dodawany co drugiej prostej szesnastce. Wartość 0,22 daje podział 55,5 do 44,5 przy pełnej sile. |
| `--accents` | 0–1 | Udział akcentów metrycznych i frazowania profilu. |
| `--length-pct` | 0–40 | Zakres zmian długości w procentach. Ochrona przed kolizją może skrócić dźwięk także przy zerze. |
| `--strum-ms` | −100 do +100 | Rozpiętość czasowa głosów akordu od dołu do góry. Znak minus odwraca kolejność. |
| `--group-chords` | `true` lub `false` | Wspólne losowanie czasu równoczesnych głosów. Rozłożenie akordu i przesunięcia bębnów działają osobno. |
| `--snare-ms` | −50 do +50 | Przesunięcie werbla w `boom_bap`. |
| `--protect-downbeat` | `true` lub `false` | Ochrona czasu stopy dokładnie na początku taktu w `boom_bap`. |

## MCP stdio

Serwer `agent-daw mcp` udostępnia narzędzie `daw_humanize`. Przykładowe argumenty dla „Kalki” wyglądają następująco.

```json
{
  "action": "compare",
  "clip": "@c1",
  "profile": "boom_bap",
  "seed": 7,
  "b_profile": "tight",
  "b_seed": 7,
  "out": "Kalka-AB",
  "start": 0,
  "end": 16,
  "limit": 8
}
```

Nazwy pól odwzorowują flagi CLI z podkreśleniami zamiast łączników. Do wyboru konkretnych nut użyj `"ids": ["@n1", "@n2"]`. Pusta lista jest błędem. Warianty B mają pola z prefiksem `b_`. Pełny schemat zwraca `tools/list`. Listę profili zwróci `daw_command` z `{"argv":["humanize","profiles"]}`.

Po sprawdzeniu `isError` i `structuredContent.ok` wybierz `structuredContent.data.a.apply` albo `structuredContent.data.b.apply`. Dla `action: preview` pole to `structuredContent.data.apply`. Przekaż obiekt bezpośrednio do następnego wywołania `daw_humanize`. Przykład użycia z aktywnym klientem Python MCP po wybraniu wariantu A wygląda tak.

```python
args = dict(action="compare", clip="@c1", profile="boom_bap", b_profile="tight", b_seed=7)
result = await client.call_tool("daw_humanize", args)
if result.isError:
    raise RuntimeError(result.content)
take = result.structuredContent["data"]["a"]
edit = dict(take["apply"], request_id="kalka-take-01")
saved = await client.call_tool("daw_humanize", edit)
if saved.isError:
    raise RuntimeError(saved.content)
```

`apply` przez to narzędzie wymaga `epoch` i `rev`. Obiekt z podglądu ma oba pola, zakres i wszystkie parametry wykonania. Jeśli inny klient zmienił projekt, powtórz podgląd. Przy utracie odpowiedzi ponów to samo żądanie z tym samym `request_id`. Przy kolejnej edycji wybierz nowy klucz. Zasady ponawiania i kody błędów opisuje [instrukcja MCP](session.md).

## Jak ocenić różnicę

W `stats` znajdziesz liczbę wybranych i zmienionych nut, liczbę zmian długości, maksymalne przesunięcie oraz wartości RMS. `rms_shift_ms` mierzy przesunięcie względem oryginału w milisekundach, `rms_velocity` zmianę siły w jednostkach MIDI. Oba uwzględniają również wybrane nuty, które nie uległy zmianie. `constrained` zlicza nuty, przy których zadziałały ograniczenia. `changes` podaje oryginalne i wynikowe wartości dla konkretnego ID. Velocity w `before` i `after` jest zaokrąglone do MIDI. Pole `velocity_delta` zachowuje ułamkową różnicę silnika.

Na Linuksie, w macOS i Windows opcja `--out` w CLI lub pole `out` w MCP tworzy nowy katalog z `original.wav`, `a.wav` i `b.wav`. Wszystkie trzy pliki pojawiają się w nim jednocześnie. Obowiązują [zasady bezpiecznego eksportu](export.md#raport-i-bezpieczeństwo-zapisu). Jeśli inny proces zajmie ścieżkę w trakcie renderowania, jego plik lub katalog pozostanie bez zmian.

Są to pełne miksy stereo 48 kHz, float32. Domyślnie obejmują czas klipu. `--start` i `--end` liczą ćwierćnuty od początku **projektu**. Granice są twarde, więc zostaw miejsce na wybrzmienie, jeśli chcesz je uwzględnić. Każdy miks jest renderowany raz. Program dobiera stałe wzmocnienie na podstawie pomiarów, celując w −14 LUFS. Jeśli któryś wariant potrzebuje większego zapasu do −1 dBTP, obniża cel wszystkim. Nie dodaje limitera. Sprawdź `data.audio.files`. Cisza, odcinek poniżej bramki pomiarowej lub niedostępna wtyczka blokują publikację.

### Ograniczenia

- Mechanizm zmienia początki, dynamikę i długości nut MIDI. Pozostawia wysokość, kontrolery CC i mapę tempa. Nie przetwarza gotowego nagrania audio ani śpiewu.
- Przeliczenie czasu uwzględnia lokalne tempo i rozdzielczość 960 PPQ. Swing działa na dokładnych pozycjach siatki. Ziarno i identyfikatory źródłowych nut wyznaczają odchylenia. Otwórz ponownie ten sam projekt, aby powtórzyć wynik. Generowanie projektu od początku tworzy nowe identyfikatory. Wtyczki losujące własne brzmienie mogą zmieniać dźwięk przy każdym renderze.
- Silnik pilnuje granic i kolejności grup nut. Zachowuje czas istniejących nakładek tej samej wysokości i długość nut z krzywymi bend, pressure lub timbre. Dodatnia velocity przy zmianie dynamiki pozostaje co najmniej na poziomie 1 MIDI. Źródłowe zero pozostaje zerem.
- Połączone kopie dostają wspólną edycję, także na innych ścieżkach. Pole `linked_clips` pokazuje pozostałe kopie. Przesunięcia w ms dotyczą miejsca wybranego klipu, a kopie zachowują te same przesunięcia w impulsach. Użyj **Make unique**, jeśli chcesz zmienić tylko jeden klip. Najpierw odmroź ścieżki zawierające edytowany klip lub jego połączone kopie.
- Dotychczasowe `midi humanize` zachowuje swój algorytm i jednostkę czasu w ćwierćnutach. Szczegóły opisuje [edycja MIDI](edit.md).
