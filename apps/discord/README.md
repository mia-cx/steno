# Steno's Discord bot

`/steno join` lets [Steno](../../README.md) record the voice channel you are in, and `/steno leave` stops it. Steno itself can start a recording too, without this bot's commands.

The bot is a workflow for [Textile](https://github.com/mia-cx/textile), which hosts it. It hands a command to the Steno on its owner's computer, and that Steno does the rest:

- It refuses everybody but its owner. That is the Discord account that signed in to Textile.
- It posts the notice in the channel, with how long you keep the sound and the text in your settings.
- It gets everybody's sound straight from Textile. This code never gets any, and it keeps nothing.

Only voice channels of servers work. A bot can't join direct messages or group calls.

## Set up

You need a Discord application with a bot, and an account on Textile.

1. In Discord's Developer Portal, leave **Interactions Endpoint URL** empty. Textile can't hear people press **Opt out here** otherwise, and then it doesn't listen.
2. Let an agent that is connected to Textile run `src/register.ts` with `discord_script_run`, granted the operation `create_application_command`. This adds the command, once.
3. Let it publish `src/steno.ts` with `discord_workflow_publish`, as `steno`, granted the families `interaction` and `webhook`. Then enable it.
4. In Steno, sign in to Textile, paste the bot's token, and add the bot to your server.

`agents.deliver`, which the bot uses, is not in Textile yet.

## Develop

`pnpm install`, and then `pnpm check`. It checks the style and the types, and runs the bot against a made-up Discord.
