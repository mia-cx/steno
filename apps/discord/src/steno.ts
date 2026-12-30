import { Client, Events, MessageFlags } from 'discord.js'
import { agents } from 'textile'

/** What Steno did with a command, by what became of it. */
const ANSWERS = {
  join: 'Steno is joining your voice channel.',
  leave: 'Steno is leaving the voice channel.',
  refused: 'Only the owner of this Steno can do that, from a voice channel in this server.',
  offline: "Steno isn't open on its owner's computer.",
}

export const client = new Client({ intents: [] })

/**
 * Hands `/steno join` and `/steno leave` to the owner's Steno, which decides whether it was its
 * owner who asked and then does it. This code never gets any sound: Textile sends that to Steno
 * directly.
 */
client.on(Events.InteractionCreate, async (interaction) => {
  if (!interaction.isChatInputCommand() || interaction.commandName !== 'steno') return
  // Discord waits three seconds, and Steno may take longer to answer.
  await interaction.deferReply({ flags: MessageFlags.Ephemeral })
  const kind = interaction.options.getSubcommand() === 'join' ? 'join' : 'leave'
  const delivery = await agents.deliver('steno', {
    kind,
    guildId: interaction.guildId,
    author: { id: interaction.user.id },
  })
  await interaction.editReply(ANSWERS[delivery === 'taken' ? kind : delivery])
})
