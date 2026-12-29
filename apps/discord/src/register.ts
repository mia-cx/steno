import { type Client, InteractionContextType, SlashCommandBuilder } from 'discord.js'

/** Adds `/steno` to the bot, in servers only. Run it once, with `discord_script_run`. */
export default async ({ client }: { client: Client }) => {
  await client.application?.commands.create(
    new SlashCommandBuilder()
      .setName('steno')
      .setDescription('Let Steno record a voice channel')
      .setContexts(InteractionContextType.Guild)
      .addSubcommand((join) =>
        join.setName('join').setDescription('Record the voice channel you are in'),
      )
      .addSubcommand((leave) => leave.setName('leave').setDescription('Stop recording and leave')),
  )
}
