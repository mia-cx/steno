/** What a Textile workflow has beyond discord.js, as far as this bot uses it. */
declare module 'textile' {
  export const agents: {
    /**
     * Hand `event` to the program that the owner keeps connected as `name`. `taken` and `refused`
     * are its own answers, and `offline` means that it isn't connected.
     *
     * Textile has this inside `agents.connect`, but doesn't export it yet.
     */
    deliver(name: string, event: unknown): Promise<'taken' | 'refused' | 'offline'>
  }
}
