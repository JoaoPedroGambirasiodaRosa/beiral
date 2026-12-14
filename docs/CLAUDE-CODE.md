# Claude Code

Mostra na ilha os pedidos de permissão e as sessões em andamento. Precisa do [Node.js](https://nodejs.org). Acrescente ao `~/.claude/settings.json`, trocando `VOCE` pelo seu usuário do Windows:

*Shows permission requests and running sessions on the island. Needs Node.js. Add this to `~/.claude/settings.json`, replacing `VOCE` with your Windows user name:*

```json
{
  "hooks": {
    "PermissionRequest": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":40}]}],
    "Notification": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":10,"async":true}]}],
    "UserPromptSubmit": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":10,"async":true}]}],
    "Stop": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":10,"async":true}]}],
    "SessionStart": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":10,"async":true}]}],
    "SessionEnd": [{"hooks":[{"type":"command","command":"node C:/Users/VOCE/AppData/Local/Beiral/claude-hook.js","timeout":10,"async":true}]}]
  }
}
```

Com o Beiral fechado, o Claude Code pergunta no terminal, como sempre. / *With Beiral closed, Claude Code asks in the terminal as usual.*
