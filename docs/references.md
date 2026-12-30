# Odczyt projektu i krótkie identyfikatory

Polecenie `snapshot --compact` pokazuje bieżącą sesję. Użyj `inspect`, żeby odczytać wybrany obiekt, a po edycji sprawdź `diff --since` z numerem poprzedniej rewizji.

## Przykład od początku

W pustym katalogu sesji pierwsza epoka ma numer 1. Jeśli masz już projekty, odczytaj aktualne `epoch` i `rev` z wyniku `snapshot`.

```sh
agent-daw project new Midnight --tempo 124
agent-daw track add Bass --type midi
agent-daw midi clip add @t1 --start 0 --length 4
agent-daw midi notes add @c1 --note 36,0,1,100
agent-daw track add Room --type bus
agent-daw mix send @t1 @b1 -16dB
agent-daw snapshot --compact
```

```text
@p1 Midnight rev=5 epoch=1
124bpm 4/4 1bar
@t1 midi Bass 0dB @i1 @s1->@b1=-16dB clips=1
@b1 bus Room 0dB
master 0dB
@i1 builtin Poly Synth
```

Ścieżka `@t1` ma jeden klip i instrument `@i1`. Wysyłka `@s1` prowadzi do magistrali `@b1`. Oznaczenie `(pre)` przy wysyłce oznacza pobranie sygnału przed tłumikiem. Krótki widok pomija domyślne ustawienia panoramy, wyciszenia i solo. Nazwy skraca do 48 znaków i zastępuje znaki sterujące spacjami. Pełne nazwy odczytasz w JSON.

```sh
agent-daw inspect @c1 --notes
agent-daw mix gain @t1 -4dB --epoch 1 --rev 5
agent-daw diff --since 5
```

Ostatnie polecenie wypisze `~ @t1 gain=-4dB`. Wariant `agent-daw --json diff --since 5` zwróci m.in. numer bieżącej rewizji w `rev` i taką tablicę w `data.changes`.

```json
[{"op":"change","ref":"@t1","fields":{"gain_db":-4.0}}]
```

## Zakres identyfikatorów

| Zapis | Obiekt |
|---|---|
| `@p1` | Aktywny projekt |
| `@t1`, `@b1` | Ścieżka audio, MIDI lub folder oraz osobno numerowana magistrala |
| `@c1`, `@n1` | Klip i nuta MIDI w określonym klipie |
| `@i1`, `@f1` | Instancja instrumentu i instancja efektu, także na kanale głównym |
| `@s1` | Wysyłka |
| `@d1`, `@param1` | Pozycja katalogu urządzeń i parametr danego rodzaju urządzenia |
| `master` | Kanał główny |

Numer identyfikuje obiekt w obrębie epoki. Przesunięcie ścieżki, zmiana nazwy lub filtrowanie zachowują numer. Usunięty obiekt zwalnia miejsce w aranżacji, ale jego numer pozostaje zarezerwowany. `undo` i `redo` przywracają wcześniejsze identyfikatory, jeśli w projekcie wracają te same obiekty. Dwa klipy mogą zawierać kopie nut o tym samym wewnętrznym UUID. Każda kopia ma własny skrót `@n…`. W klipach połączonych silnik nadal propaguje edycje.

Przy `project new`, `project open` i `project restore` zmienia się epoka. Ten sam zapis `@t1` może wówczas wskazywać inną ścieżkę. **Przekazuj odczytane `--epoch` i `--rev` przy edycjach i kolejnych stronach odczytu.** Bez tych opcji polecenie działa na aktualnym stanie.

- Kod 11 oznacza m.in. nieaktualną epokę, usunięty obiekt lub błędny rodzaj referencji. Pobierz nowy `snapshot`.
- Kod 12 przy niezgodności `--rev` oznacza, że projekt zmienił się od odczytu. Sprawdź `diff --since` przed ponowną edycją.
- Kod 2 oznacza błędne argumenty, np. `--limit 0`.

## Wybór danych i stron

```sh
agent-daw --json snapshot
agent-daw snapshot --compact --type midi --query bass
agent-daw --json snapshot --track @t1 --track @b1 --limit 1 --offset 0
agent-daw inspect @p1 --limit 24
agent-daw inspect @t1 --clips --fx
agent-daw inspect @b1 --fx
agent-daw inspect @c1 --notes --offset 0 --limit 16
```

| Odczyt | Co obejmuje `--offset` i `--limit` |
|---|---|
| `snapshot` lub `inspect @p1` | Ścieżki po filtrowaniu w kolejności projektu, razem z magistralami. Kanał główny jest osobnym polem. |
| `inspect @t1` lub `inspect @b1` | Klipy. Domyślnie otrzymasz też instrument i efekty. `--clips` lub `--fx` pozwala wybrać jedną część. |
| `inspect @c1 --notes` | Nuty MIDI od początku klipu. Samo `inspect @c1` podaje podsumowanie, w tym liczbę nut albo dane pliku audio. |

W każdym z tych odczytów pierwsza pozycja ma indeks 0. Domyślny limit to 64, dozwolony zakres wynosi 1–1024. Pola `total`, `offset`, `limit` i `next_offset` dotyczą bieżącej kolekcji. W następnej komendzie użyj `next_offset` jako `--offset` z tymi samymi filtrami. Wartość `null` kończy odczyt. W widoku krótkim wskazówka `next --offset …` pojawia się tylko wtedy, gdy jest kolejna strona.

`--type` przyjmuje `audio`, `midi` (także `instrument`), `bus` lub `folder`. `--query` szuka fragmentu nazwy bez rozróżniania wielkości liter. Można wielokrotnie podać `--track`. Wyniki obejmują wskazane ścieżki spełniające pozostałe filtry.

Pełny `snapshot` zawiera tempo, metrum i ich zmiany, znaczniki, długość projektu, mikser, routing, urządzenia oraz pierwsze 64 klipy każdej ścieżki na stronie. Po kolejne klipy sięgnij przez `inspect @t1 --clips --offset 64`. Pozycje i długości podano w ćwierćnutach od zera. Pozycja klipu jest liczona od początku projektu, a nuty od początku klipu. Velocity ma skalę 0–127. Parametry urządzeń odczytasz osobno przez `inspect @f1 --params`.

## Jak czytać różnice

`diff --since N` porównuje dwa stany w jednej epoce. Jeśli po edycji przywrócono dokładnie poprzedni stan, lista jest pusta. Kolejność operacji pokazuje `history`.

| Tekst | JSON `op` | Znaczenie |
|---|---|---|
| `+` | `add` | Nowy obiekt i jego podsumowanie |
| `~` | `change` | Zmienione pola. Wartość `null` oznacza usunięte ustawienie. |
| `-` | `remove` | Usunięty obiekt z jego dawnym skrótem |

Zmiana wysokości nuty daje `notes_changed` przy klipie, a edycja krzywej daje `automation_changed` przy kanale. Pola takie jak `state_changed` sygnalizują zmianę bez przesyłania stanu binarnego wtyczki. Różnice służą do wybrania obiektów, które trzeba odczytać ponownie. Do odtworzenia całego projektu służą zapis projektu i historia sesji.
