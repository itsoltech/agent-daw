# Humanizacja MIDI i porównanie wykonań

Humanize tworzy dwa warianty wykonania istniejącej partii MIDI. Możesz zaznaczyć sam hi-hat, zostawić stopę i bas bez zmian, a potem porównać oba wykonania z oryginałem w pełnym miksie. Dopiero zatwierdzenie zmienia nuty w projekcie. Profil określa sposób gry, a ziarno pozwala odtworzyć te same odchylenia. Silnik działa lokalnie i nie wymaga modelu AI.

Jeśli chcesz tylko urozmaicić siłę uderzeń podczas odtwarzania, włącz [Velocity variation na ścieżce](mixer.md#dynamika-podczas-odtwarzania). To ustawienie pozostawia nuty w klipie bez zmian i działa też na kroki arpeggiatora.

![Odsłuch wariantu A w piano roll. Widać ustawienia Boom bap oraz zmiany dynamiki i czasu względem oryginału.](humanize.png)

## Pierwszy odsłuch

Zbuduj program według [README](../README.md). W katalogu repozytorium wykonaj poniższe polecenia. Wybierz pusty katalog dla wyników.

```sh
python3 examples/humanize.py --out .local/kalka
./agent-daw gui .local/kalka/Kalka.cdz
```

[„Kalka”](../examples/humanize.py) to osiem taktów w d-moll przy 94 BPM. Bębny, bas, pianino elektryczne i melodia korzystają z wbudowanych instrumentów. Skrypt zapisuje oryginalny projekt, raport `comparison.json` oraz trzy pliki WAV w `compare/`. Opcja `--project-only` pomija raport i renderowanie.

1. Zaznacz klip MIDI na ścieżce **Drums** i naciśnij **F7** albo kliknij dwukrotnie klip. W piano roll wybierz **Humanize** obok **Quantize**. Bez zaznaczenia pracujesz na całym widocznym klipie. Jeśli zaznaczysz nuty przed otwarciem okna, możesz przełączać **Selection** i **Whole clip**.
2. Naciśnij **Play** albo spację. W trybie **Song** usłyszysz pętlę w miksie. W trybie **Pattern** gra otwarty klip. Jeśli projekt już grał, zmiany wariantu zachowują bieżącą pozycję. Przy efektach z wejściem MIDI może wystąpić krótka przerwa podczas przeładowania silnika.
3. Przełączaj **Original**, **A** i **B**. Na tej ścieżce usłyszysz **Boom bap** w wariancie A i **Tight** w B. Posłuchaj relacji werbla i hi-hatu do basu, zwłaszcza w taktach 4 i 8.
4. Przesuń **Amount** i sprawdź różnicę. **Regenerate** zwiększa ziarno o jeden. Zmiana profilu pozostawia ziarno, **Reset** przywraca ustawienia profilu łącznie z ziarnem. Wykres pokazuje do 64 nut w kolejności z oryginału. Najedź na słupek, aby odczytać velocity i przesunięcie.
5. **Apply A** albo **Apply B** zapisuje wybrany wariant. **Ctrl+Z** (na macOS **⌘Z**) cofa całość. **Cancel** lub **Esc** zamyka porównanie bez zmiany nut. Ustawienia obu wariantów są tymczasowe. Plik `.cdz` zapisuje zatwierdzone nuty.

Odsłuch w oknie zachowuje poziomy miksu. Wyrównanie głośności dotyczy eksportu porównawczego. Polecenie `gui PLIK.cdz` otwiera plik bezpośrednio. Aby zaimportować pracę z okna do aktywnej sesji CLI/MCP, uruchom `gui` bez ścieżki, zapisz kopię i zamknij okno. Obowiązuje [kontrola rewizji](session.md).

## Profile

Przy otwieraniu okna program proponuje profil **A**. **B** zaczyna od **Tight**. W menu **Profile** możesz wybrać dowolny z 21 profili dla każdego wariantu. Zmiana zaznaczenia w otwartym oknie zachowuje ustawienia.

- W samplerze program rozpoznaje [40 brzmień](mixer.md#instrumenty-akustyczne) po nazwach próbek we wszystkich strefach, także po zmianie nazwy ścieżki lub zebraniu plików projektu.
- W **Poly Synth** i **Hybrid Synth** sprawdza aktualne brzmienie. Przy własnych ustawieniach może rozpoznać rolę partii po rejestrze, długościach i rytmie widocznych nut. Jeśli zaznaczysz nuty przed otwarciem okna, przy tej ocenie uwzględni tylko zaznaczone.
- W **Instrument Rack** bierze pod uwagę aktywne warstwy oraz zakresy klawiszy i velocity. Spróbuj zaznaczyć osobno bas i akordy w **Left Hand Split**. Jeśli zaznaczenie obejmuje jednocześnie perkusję i klawisze, punktem wyjścia jest **Natural**.
- Włączony **Arp** na ścieżce klipu lub jego połączonej kopii ma pierwszeństwo. Wariant A zaczyna od **Pulse** z wyzerowanymi **Timing**, **Offset**, **Swing**, **Strum** i **Length**. Dzięki temu głosy akordu trafiają razem na pierwszy krok. Ręczny wybór profilu lub **Reset** przywraca zwykłe ustawienia profilu.

| Profil w CLI i MCP | Kiedy program wybiera go dla A | Co zmienia |
|---|---|---|
| `natural` | Timpani, mieszane mapy próbek i pozostałe nierozpoznane instrumenty | Niewielki rozrzut, akcenty metryczne i wspólne przesunięcie akordu. |
| `boom_bap` | Wbudowane zestawy perkusyjne poza tymi, dla których program proponuje Club Drums | Reguły GM dla stopy 35/36, werbla 38/40 i hi-hatu 42/44/46. Chroni początek stopy na pierwszej części taktu, opóźnia werbel o 15 ms i stosuje swing 0,22. |
| `tight` | Tylko po ręcznym wyborze | Małe odchylenia wokół siatki i delikatne akcenty. |
| `bass` | Electric Bass, Picked Bass, Pizzicato Bass, Finger Bass | Stabilniejsze wejścia na pulsie, krótsze dźwięki między uderzeniami i przesunięcie o +5 ms. |
| `keys` | Grand Piano, Upright Piano, Pipe Organ, Electric Piano i syntezatorowe Keys | Wyróżnia najwyższy głos i rozkłada akord na 8 ms. |
| `guitar` | Concert Harp, Dan Tranh, Plucked Psaltery | Wzmacnia dolny głos, rozkłada akord na 28 ms i skraca dźwięki. |
| `strings` | Pizzicato Violins, Pizzicato Cellos i syntezatorowe Strings | Zwiększa dynamikę do środka taktu i zwykle wydłuża dźwięki. |
| `melody` | Tylko po ręcznym wyborze | Kształtuje łuk dynamiki i skraca dźwięki pod koniec taktu. |
| `strumming` | Cztery gitary i Strumstick | Zmienia kierunek kolejnych uderzeń. Rozkłada akord na 32 ms, akcentuje strunę uderzoną jako pierwszą i skraca lżejsze uderzenia powrotne. |
| `winds` | Instrumenty dęte drewniane i blaszane oraz syntezatorowe Brass | Wzmacnia środek frazy, a jej ostatnią nutę ścisza i skraca, zostawiając czas na oddech. |
| `bowing` | Solo Violin, sekcje Chamber, Bowed Bass, Staccato Violins i Staccato Cellos | Wygładza przejścia między dźwiękami różnej wysokości granymi legato. Przy oddzielnych pociągnięciach smyczka i powtórzeniach zmienia akcent i długość dźwięku. |
| `pocket_drums` | Ręczny wybór | Stopa wyznacza początek taktu. Werbel gra na przemian wyraźne akcenty i ciche odpowiedzi, a hi-hat różnicuje mocne i słabe części pulsu. |
| `pocket_keys` | Ręczny wybór | Podkreśla i dłużej trzyma górny głos, odciąża środek akordu. Zmienia rozpiętość krótkich rozłożeń i kierunek odpowiedzi. |
| `pocket_bass` | Ręczny wybór | Zbliża wejścia do pobliskiej stopy, skraca przednuty i zostawia miejsce na następne uderzenie. |
| `pocket_melody` | Ręczny wybór | Akcentuje wejścia i szczyty linii, wycisza i wydłuża zakończenia fraz przed przerwą. |
| `club_drums` | Zestawy takie jak Electronic Pulse i House Kit lub rytm ze stopą na czterech kolejnych ćwierćnutach | Chroni czas każdej stopy GM 35/36. Różnicuje kolejne uderzenia hi-hatu, łagodzi ciche uderzenia werbla i podkreśla przejścia pod koniec taktu. |
| `sub_bass` | Syntezatorowe Bass i 808, niska linia jednogłosowa | Zachowuje wejścia na pulsie i skraca nuty, żeby zostawić miejsce na kolejny atak. |
| `pulse` | Pluck, Arp, krótkie regularne figury lub włączony arpeggiator | Przeplata mocniejsze i lżejsze ataki. Przy włączonych zmianach długości skraca powtarzane nuty. |
| `pads` | Pad, Choir i długo trzymane akordy | Delikatnie rozkłada akord w czasie, uwypukla skrajne głosy, a środkowe gra ciszej i dłużej. |
| `lead` | Brzmienia Lead i jednogłosowe melodie w wyższym rejestrze | Podkreśla wejście i lokalne szczyty melodii, łączy bliskie dźwięki i zostawia miejsce na oddech przed pauzą. |
| `percussion` | Marimba, Xylophone, Glockenspiel, brzmienia Bell, Afro Marimba i Courtyard Bars | Naśladuje mocniejsze uderzenie pałeczki i krótsze, lżejsze odbicie. Traktuje numery MIDI jako wysokości dźwięków, bez mapy bębnów GM. |

Przy częściowym zaznaczeniu silnik uwzględnia rytm i frazy całego widocznego klipu. W **Strumming** i **Bowing** pełna miara ciszy rozpoczyna cykl od nowa. W **Winds** frazę kończy pauza trwająca co najmniej pół miary, zmiana metrum lub koniec drugiego taktu frazy.

**Timing** i **Velocity** regulują losowy rozrzut czasu i siły uderzenia. **Accents** steruje akcentami profilu, a **Length** zmianami długości nut, w tym przerwami na oddech. W **Strumming** ustaw **Strum** na −32 ms, żeby zacząć od najwyższego dźwięku akordu. Przy włączonym **Group chords** głosy dostają wspólne losowe przesunięcie. **Strum** nadal rozkłada je w czasie.

### Puls, fraza i ekspresja

Zacznij od **Amount** 40% i słuchaj partii w miksie. Poniższe suwaki przyjmują w oknie wartości 0–100%, a w CLI i MCP od 0 do 1. W 15 wcześniejszych profilach wszystkie cztery mają domyślnie wartość zero.

| Suwak | Kiedy go użyć |
|---|---|
| **Anchor** | Gdy wejścia na pulsie powinny pozostać równe. Zmniejsza dodatkowe przesunięcie nut zaczynających się dokładnie na miarę. W 4/4 chodzi o każdą ćwierćnutę, w 6/8 o dwie ćwierćnuty z kropką. |
| **Preserve timing** | Gdy muzyk już zagrał niektóre nuty wcześniej lub później. Ogranicza dodatkowe przesunięcie, jeśli początek nuty nie wypada ani na prostej trzydziestodwójce, ani na szesnastce triolowej. |
| **Phrasing** | Gdy wszystkie uderzenia w melodii brzmią równie mocno. Zmienia velocity kolejnych nut tak, by fraza narastała i cichła. Nowa fraza zaczyna się po co najmniej pół miary ciszy, po dwóch taktach od początku poprzedniej frazy lub przy zmianie metrum. |
| **Expression** | Gdy chcesz ukształtować brzmienie w trakcie jednej trzymanej nuty. Dodaje delikatne krzywe nacisku, barwy i odchylenia wysokości do 3 centów. Przed końcem dźwięku wracają do wartości wyjściowych. Domyślnie wyłączone w każdym profilu. |

**Anchor** i **Preserve timing** nie kwantyzują nut. Przy 75% pozostaje około jednej czwartej przesunięcia, które profil dodałby do danego wejścia. Ochrona czasu pozwala nadal zmieniać dynamikę i długość. Aby zachować także siłę i długość stopy, zaznacz do edycji wyłącznie pozostałe bębny.

W **Club Drums** opcja **Protect all kicks** chroni czas każdej stopy, również synkopowanej. W **Sub Bass** opcja **Lock to beat** chroni nuty zaczynające się dokładnie na miarę. Obie są domyślnie włączone. W **Boom bap** i **Pocket Drums** opcja **Protect downbeat** dotyczy stopy na początku taktu.

**Expression** działa w profilach **Winds**, **Bowing**, **Lead**, **Melody**, **Pocket Melody**, **Strings**, **Pads** i **Natural**. Nuta musi wybrzmiewać w klipie przez co najmniej 300 ms po zmianach czasu i długości. Jeśli ma już choć jedną [krzywą ekspresji](edit.md#ekspresja-pojedynczych-nut-i-kontrolery), program pozostawia wszystkie trzy bez zmian. Pomija też nuty o zerowej sile i nakładające się nuty tej samej wysokości, także z innych klipów na tej ścieżce. W połączonych kopiach krzywe kończą się przed wybrzmieniem najkrótszej słyszalnej wersji nuty. Jeśli w którejś kopii zabrakłoby 300 ms na pełny gest, program pomija tę nutę. Reakcja na krzywe zależy od instrumentu.

Włączony arpeggiator, wbudowany zestaw bębnów lub aktywna warstwa bębnów w **Instrument Rack** wyłączają dodawanie ekspresji dla całego klipu. Wystarczy, że taki instrument lub arpeggiator występuje na ścieżce jednej z połączonych kopii.

### Wspólna fraza Pocket

Ustaw tę samą wartość **Seed** dla współgrających partii. Cztery profile Pocket korzystają ze wspólnego wzoru pulsu i dynamiki. Pozycja w utworze i metrum określają miejsce nuty w czterotaktowej frazie, także w klipach zaczynających się w środku taktu. Na początku drugiego taktu muzycy mają tendencję do lekkiego opóźniania wejść, a na początku trzeciego wchodzą wcześniej. Motyw wraca po czterech taktach z drobnymi zmianami. Tempo projektu pozostaje bez zmian. W metrum 6/8 akcenty przypadają na dwie ćwierćnuty z kropką.

1. W trybie **Song** (aranżacja) otwórz **Humanize** dla głównego klipu MIDI i wybierz jeden z profili Pocket. W panelu **Play together** pod ustawieniami przypisz pozostałym klipom MIDI dowolne role Pocket. **Off** zostawia partię bez zmian. Panel pojawia się, jeśli dostępne są inne pasujące klipy.
2. W dodatkowych partiach zmienią się tylko nuty zaczynające się w czasie głównego klipu. Nuta na jego początku wchodzi do zakresu, nuta dokładnie na końcu pozostaje bez zmian. Zaznaczenie w piano roll zawęża główną partię. Panel pomija dodatkowe klipy połączone oraz klipy na zamrożonych ścieżkach.
3. **Seed** i **Amount** są wspólne dla wybranych partii danego wariantu. Pozostałe suwaki regulują partię główną. Ustaw role osobno dla **A** i **B**, posłuchaj ich na tle **Original** i zatwierdź wybrany wariant. Jedno **Ctrl+Z** cofa wszystkie partie. W trybie **Pattern** słychać tylko otwarty klip.

W **Pocket Drums** ochrona stopy dotyczy dokładnej kreski taktowej. Werbel dostaje domyślnie dodatkowe 4 ms. Wszystkie profile Pocket zaczynają z zerowym **Swing**, żeby zachować zagrane opóźnienia. Zmniejsz **Timing**, aby ograniczyć ruch wokół tych pozycji, a **Accents**, aby zostawić więcej pierwotnej dynamiki.

W **Pocket Keys** z włączonym **Group chords** krótko rozłożone akordy są jedną grupą, jeśli co najmniej trzy różne dźwięki są trzymane razem, a ich początki mieszczą się w 45 ms i 80 impulsach od pierwszego. Profil zachowuje proporcje odstępów i reguluje szerokość rozłożenia. Ujemny **Strum** stopniowo odwraca kolejność. Przy zerze znika zmiana rozpiętości. W rozłożonym akordzie najsilniejsza ochrona czasu wybrana przez **Anchor** lub **Preserve timing** obejmuje całą grupę. Wyłącz **Group chords**, jeśli bliskie sobie początki są niezależnymi dźwiękami melodii.

**Pocket Bass** szuka stopy GM 35/36 w innych klipach MIDI. Uwzględnia wbudowane Drum Machine, Drum Designer, Drum Sampler i włączoną warstwę perkusyjną Instrument Rack z jej zakresami klawiszy, velocity i transpozycją. Pomija wyciszone klipy, nieaktywne podejścia i wyciszone ścieżki. Bierze pod uwagę stopę do 50 ms od wejścia basu i do 90 ms od końca nuty. Suwak **Length** reguluje przerwy przed stopą. Bez takiej ścieżki bas nadal frazuje według pulsu i odstępów między nutami.

## CLI

W CLI i MCP domyślny profil A to `natural`. Aby odtworzyć wybór z okna dla gitary, użyj `--profile strumming --b-profile tight --b-seed 7`. Pełne ustawienia wszystkich profili wyświetlisz bez aktywnej sesji przez `./agent-daw --json humanize profiles`.

```sh
./agent-daw project open .local/kalka/Kalka.cdz
./agent-daw --json humanize preview @c1 --profile boom_bap --pitch 42 --from 0 --to 4
./agent-daw humanize compare @c1 --profile boom_bap --b-profile tight --b-seed 7 \
  --out .local/kalka/takty-1-4 --start 0 --end 16
./agent-daw --json humanize compare @c1 --profile boom_bap --seed 7 --b-seed 7 \
  --amount 1 --b-amount 0.4 --b-snare-ms 8 --limit 8
```

Żeby zmienić tylko akcenty i dynamikę partii **Keys** w „Kalce”, wyzeruj rozrzut czasu, rozłożenie akordów i zmiany długości. W podglądzie sprawdź, czy `stats.max_shift_ms` i `stats.lengths_changed` wynoszą zero.

```sh
./agent-daw --json humanize preview @c3 --profile keys --amount 0.6 \
  --timing-ms 0 --strum-ms 0 --length-pct 0 --phrase 0.5
```

W „Kalce” klip `@c4` zawiera melodię **Echo**. Porównaj tę samą frazę z ekspresją i bez niej. Wariant B dziedziczy profil, siłę i ustawienia rytmiczne A. W obu wariantach ustaw to samo ziarno, żeby jedyną różnicą były krzywe długich nut.

```sh
./agent-daw --json humanize compare @c4 --profile lead --amount 0.7 \
  --anchor 0.8 --preserve 1 --phrase 0.5 --expression 0 --seed 7 \
  --b-expression 0.6 --b-seed 7 --out .local/kalka/echo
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
./agent-daw apply --atomic --op "humanize apply @c2 --profile pocket_bass --seed 7" \
  --op "humanize apply @c3 --profile pocket_keys --seed 7" \
  --op "humanize apply @c4 --profile pocket_melody --seed 7" \
  --op "humanize apply @c1 --profile pocket_drums --seed 7"
```

W transakcji kolejne operacje czytają wynik poprzednich. Aby bas odpowiedział na oryginalną stopę, umieść go przed perkusją. Przy innych projektach sprawdź przypisanie klipów do partii.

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
| `--anchor` | 0–1 | Ogranicza przesunięcia wejść na miarę. |
| `--preserve` | 0–1 | Ogranicza przesunięcia wejść poza siatkami 1/32 i 1/16T. |
| `--phrase` | 0–1 | Kształtuje łuk dynamiki między pauzami, niezależnie od `--accents`. |
| `--expression` | 0–1 | Dodaje krzywe nacisku, barwy i wysokości do [wybranych długich nut](#puls-fraza-i-ekspresja). Domyślnie 0. |
| `--length-pct` | 0–40 | Zakres zmian długości w procentach. Ochrona przed kolizją może skrócić dźwięk także przy zerze. |
| `--strum-ms` | −100 do +100 | Czas między pierwszym i ostatnim głosem akordu. Znak minus odwraca kolejność. W `strumming` ustala kierunek pierwszego uderzenia we frazie. W `pocket_keys` steruje także zmianą już istniejącego rozłożenia. |
| `--group-chords` | `true` lub `false` | Wspólne losowanie czasu równoczesnych głosów. Rozłożenie akordu i przesunięcia bębnów działają osobno. |
| `--snare-ms` | −50 do +50 | Przesunięcie werbla w `boom_bap`, `pocket_drums` i `club_drums`. |
| `--protect-downbeat` | `true` lub `false` | Chroni czas stopy na początku taktu w `boom_bap` i `pocket_drums`, każdej stopy w `club_drums` oraz wejść na miarę w `sub_bass`. |

## MCP stdio

Serwer `agent-daw mcp` udostępnia narzędzie `daw_humanize`. Przykładowe argumenty dla „Kalki” wyglądają następująco.

```json
{
  "action": "compare",
  "clip": "@c1",
  "profile": "pocket_drums",
  "seed": 7,
  "b_profile": "boom_bap",
  "b_seed": 7,
  "out": "Kalka-AB",
  "start": 0,
  "end": 16,
  "limit": 8
}
```

Nazwy pól odwzorowują flagi CLI z podkreśleniami zamiast łączników. Do wyboru konkretnych nut użyj `"ids": ["@n1", "@n2"]`. Pusta lista jest błędem. Dla A podaj `anchor`, `preserve`, `phrase` i `expression` według potrzeb. Wariant B ma pola z prefiksem `b_`, np. `b_expression`. Pełny schemat zwraca `tools/list`. Listę profili zwróci `daw_command` z `{"argv":["humanize","profiles"]}`.

Po sprawdzeniu `isError` i `structuredContent.ok` wybierz `structuredContent.data.a.apply` albo `structuredContent.data.b.apply`. Dla `action: preview` pole to `structuredContent.data.apply`. Przekaż obiekt bezpośrednio do następnego wywołania `daw_humanize`. Przykład użycia z aktywnym klientem Python MCP po wybraniu wariantu A wygląda tak.

```python
args = dict(action="compare", clip="@c1", profile="pocket_drums", b_profile="boom_bap", b_seed=7)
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

`stats.expression_changed` podaje liczbę nut, którym program dodał ekspresję. W przykładzie **Echo** porównaj tę liczbę w `data.a` i `data.b`. Dla zmienionych krzywych w `changes` zobaczysz pola `bend`, `pressure` i `timbre` w `before` i `after`.

Na Linuksie, w macOS i Windows opcja `--out` w CLI lub pole `out` w MCP tworzy nowy katalog z `original.wav`, `a.wav` i `b.wav`. Wszystkie trzy pliki pojawiają się w nim jednocześnie. Obowiązują [zasady bezpiecznego eksportu](export.md#raport-i-bezpieczeństwo-zapisu). Jeśli inny proces zajmie ścieżkę w trakcie renderowania, jego plik lub katalog pozostanie bez zmian.

Są to pełne miksy stereo 48 kHz, float32. Domyślnie obejmują czas klipu. `--start` i `--end` liczą ćwierćnuty od początku **projektu**. Granice są twarde, więc zostaw miejsce na wybrzmienie, jeśli chcesz je uwzględnić. Każdy miks jest renderowany raz. Program dobiera stałe wzmocnienie na podstawie pomiarów, celując w −14 LUFS. Jeśli któryś wariant potrzebuje większego zapasu do −1 dBTP, obniża cel wszystkim. Nie dodaje limitera. Sprawdź `data.audio.files`. Cisza, odcinek poniżej bramki pomiarowej lub niedostępna wtyczka blokują publikację.

### Ograniczenia

- Mechanizm zmienia początki, dynamikę i długości nut MIDI. Opcjonalnie dodaje ekspresję pojedynczych nut. Numer nuty MIDI, kontrolery CC i mapa tempa pozostają bez zmian. Humanize w piano roll nie przetwarza gotowego nagrania audio ani śpiewu.
- Przeliczenie czasu uwzględnia lokalne tempo i rozdzielczość 960 PPQ. Swing działa na dokładnych pozycjach siatki. Profile Pocket wyznaczają odchylenia z ziarna, pozycji w utworze, metrum i partii MIDI, niezależnie od identyfikatorów nut. Pozostałe profile korzystają też z identyfikatorów, które zmienią się po wygenerowaniu projektu od początku. Wtyczki losujące własne brzmienie mogą zmieniać dźwięk przy każdym renderze.
- Silnik pilnuje granic i kolejności grup nut. Zachowuje czas istniejących nakładek tej samej wysokości i długość nut z krzywymi bend, pressure lub timbre. Zmiana dynamiki zachowuje dodatnią siłę uderzenia. Źródłowe zero pozostaje zerem.
- Połączone kopie dostają wspólną edycję, także na innych ścieżkach. Pole `linked_clips` pokazuje pozostałe kopie. Przesunięcia w ms dotyczą miejsca wybranego klipu, a kopie zachowują te same przesunięcia w impulsach. Użyj **Make unique**, jeśli chcesz zmienić tylko jeden klip. Najpierw odmroź ścieżki zawierające edytowany klip lub jego połączone kopie.
- Dotychczasowe `midi humanize` zachowuje swój algorytm i jednostkę czasu w ćwierćnutach. Szczegóły opisuje [edycja MIDI](edit.md).
