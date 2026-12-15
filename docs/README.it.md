<p align="center"><img src="assets/hero.svg" alt="NIVO Codex Account Switcher" width="100%"></p>
<p align="center"><a href="../README.md">English</a> · <a href="README.ru.md">Русский</a> · <b>Italiano</b> · <a href="README.zh-CN.md">简体中文</a></p>

# I tuoi account Codex, in un solo posto

NIVO è un gestore di account Codex per Windows, scritto in Rust. Mostra le quote residue e gli orari di ripristino e cambia l'accesso usato dalla CLI e da Codex Desktop. L'interfaccia si ispira a Material You: palette Iris, Menta e Rosa, temi chiaro, scuro e di sistema.

![Account dimostrativi](assets/accounts-light.png)

Gli account nelle immagini sono fittizi.

## Primi passi

1. Installa la CLI di Codex e accedi.
2. Scarica `Nivo-Windows-x64.zip` dalle [release](https://github.com/jgchkcu-maker/nivo-codex-account-switcher/releases/latest), estrai i file e avvia `Nivo.exe`.
3. Importa l'accesso attuale oppure scegli **Aggiungi account** per accedere dal browser.
4. Seleziona **Cambia** sul profilo desiderato e conferma.

Se la CLI non viene trovata, imposta `NIVO_CODEX` con il percorso assoluto di `codex.exe`.

> [!IMPORTANT]
> Il cambio chiude Codex Desktop e lo riavvia se era aperto. Salva prima il lavoro. Le sessioni CLI già aperte mantengono il vecchio accesso.

## Funzioni

- Quote settimanali e di cinque ore, orari di ripristino e percentuale nella barra delle applicazioni.
- Quattro lingue: inglese, russo, italiano e cinese semplificato.
- Note, ordinamento dei profili e ripristino dell'accesso precedente in caso di errore.
- Avvio con Windows, icona nell'area di notifica e animazioni ridotte.

`Ctrl+1`: account. `Ctrl+2`: impostazioni. `Escape`: chiudi la finestra di dialogo. Anteprima senza accesso: `Nivo.exe --demo --italian`.

## Dati e compilazione

Il repository non include account reali, token o sessioni. I profili vengono conservati localmente e contengono credenziali non cifrate da NIVO. Consulta [archiviazione e privacy](PRIVACY.md), [guida completa](REFERENCE.md) e [traduzioni](../CONTRIBUTING.md).

Servono Windows x64, PowerShell 7, Rust stable GNU con rustfmt e MinGW-w64 (`gcc` e `windres` nel `PATH`).

```powershell
git clone https://github.com/jgchkcu-maker/nivo-codex-account-switcher.git
cd nivo-codex-account-switcher
./build.ps1
```

Progetto indipendente, non affiliato a OpenAI o Google. Licenza [MIT](../LICENSE).
