> **Status note (2026-12-22):** This is an early historical report. The current
> implementation, review findings, and roadmap live in
> [`docs/TECHNICAL-ASSESSMENT.md`](docs/TECHNICAL-ASSESSMENT.md),
> [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), and
> [`docs/ROADMAP.md`](docs/ROADMAP.md). Some claims below (e.g. "Replayability")
> are not implemented yet.

# JFP-Sensor-Interface: Executive Summary

## 1. Problem (The Market Gap)
Rynek percepcyjnych systemów AI (Vision/Audio) jest zdominowany przez systemy zorientowane na "wykrywanie" (detect-centric), które operują na surowym wideo/audio. Systemy te są:
- **Nieprzezroczyste:** Brak dowodów na to, co widział sensor przed analizą modelu (brak ścieżki audytu).
- **Halucynogenne:** Brak weryfikacji danych wejściowych ("pewność" jest liczbą, nie faktem).
- **Zależne od modelu:** Agent musi "widzieć" (przetwarzać obraz), zamiast "wiedzieć" (czytać atomy).
- **Brak audytowalności:** Zmiana decyzji modelu po czasie jest niemożliwa do udowodnienia (brak SHA-256 proof chain).

## 2. Rozwiązanie: JFP-Sensor-Interface (Digital Matrix)
Wprowadzamy standard **Certyfikowanego Atomu**, który oddziela percepcję od interpretacji. Moduł działa jako "matryca cyfrowa" dla systemów autonomicznych.

### Główne filary:
- **Atomization:** Konwersja surowych danych sensorowych (Vision/Sonic) na ustrukturyzowane, matematyczne fakty (atomy).
- **Constitutional Enforcement (JFP-Box):** Bramka walidacyjna odrzucająca niepewne dane (confidence < 0.7) przed ich przetworzeniem.
- **Proof-of-Perception (JFP-Paradox):** Każdy atom jest logowany w SHA-256 hash-chain. Mamy niezaprzeczalny dowód: *Co, kiedy, z jakim zaufaniem i z którego źródła zostało wykryte*.
- **Universal Contract:** Ujednolicony format danych (`SpatialPayload`, `SonicPayload`) niezależny od dostawcy sensora (MediaPipe, SoundSDK, etc.).

## 3. Przewaga Technologiczna
- **Determinizm:** Agent otrzymuje fakty, nie obraz. Brak potrzeby "zgadywania" (AI-agnostic).
- **Audytowalność:** Pełna historia percepcji zapisana w pliku logów, możliwa do odtworzenia (Replayability).
- **Efektywność:** Drastyczna redukcja narzutu na CPU/VRAM — przesyłamy atomy, nie klatki wideo.

## 4. Cel Operacyjny
Stworzenie otwartego crate'a (Rust), który stanie się standardem dla audytowalnej percepcji w ekosystemie JFP i poza nim.
