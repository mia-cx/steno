import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { Client, ClientApplication } from 'discord.js'
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import register from '../src/register.ts'
import { client } from '../src/steno.ts'
import { agents } from './textile.ts'

const BOT = '345678901234567890'
const SERVER = '223456789012345678'
const ANNA = { id: '456789012345678901', username: 'anna', discriminator: '0', avatar: null }

/** A made-up Discord that remembers what it was asked. */
const calls: Array<{ method: string | undefined; path: string | undefined; body: unknown }> = []
const discord = createServer(async (request, response) => {
  let body = ''
  for await (const chunk of request) body += chunk
  calls.push({
    method: request.method,
    path: request.url?.replace(/^\/v\d+/, ''),
    body: body === '' ? undefined : JSON.parse(body),
  })
  response.setHeader('content-type', 'application/json')
  response.end(JSON.stringify({ id: '1', channel_id: '2', author: ANNA, name: 'steno', type: 1 }))
})

/** Points a client at the made-up Discord, as the bot that Textile runs this for. */
const connect = (to: Client) => {
  const { port } = discord.address() as AddressInfo
  to.rest.options.api = `http://127.0.0.1:${port}`
  to.rest.setToken('made-up')
  Object.assign(to, {
    application: Reflect.construct(ClientApplication, [to, { id: BOT }]),
  })
}

beforeAll(async () => {
  await new Promise<void>((resolve) => discord.listen(0, '127.0.0.1', resolve))
  connect(client)
})
afterAll(() => new Promise((resolve) => discord.close(resolve)))
beforeEach(() => {
  calls.length = 0
  agents.deliver.mockReset()
})

/** Somebody types a command, as Discord sends it to the bot. */
const type = (name: string, subcommand: string) => {
  const actions = Reflect.get(client, 'actions')
  actions.InteractionCreate.handle({
    id: '700000000000000001',
    application_id: BOT,
    type: 2,
    token: 'made-up-interaction',
    version: 1,
    guild_id: SERVER,
    channel_id: '2',
    member: { user: ANNA, roles: [], permissions: '0' },
    entitlements: [],
    authorizing_integration_owners: {},
    data: { id: '3', name, type: 1, options: [{ type: 1, name: subcommand, options: [] }] },
  })
}

const answer = () => calls.find(({ method }) => method === 'PATCH')?.body

describe('/steno', () => {
  it.each([
    ['join', 'taken', 'Steno is joining your voice channel.'],
    ['leave', 'taken', 'Steno is leaving the voice channel.'],
    ['join', 'refused', 'Only the owner of this Steno can do that'],
    ['leave', 'offline', "Steno isn't open"],
  ] as const)('hands over %s, and says what became of it when %s', async (kind, delivery, said) => {
    agents.deliver.mockResolvedValue(delivery)
    type('steno', kind)
    await vi.waitFor(() =>
      expect(answer()).toMatchObject({ content: expect.stringContaining(said) }),
    )
    // Who asked comes from Discord, and Steno compares it with its owner.
    expect(agents.deliver.mock.calls).toEqual([
      ['steno', { kind, guildId: SERVER, author: { id: ANNA.id } }],
    ])
    // Only the person who typed it sees the answer.
    expect(calls[0]).toMatchObject({ method: 'POST', body: { type: 5, data: { flags: 64 } } })
  })

  it('leaves other commands to the rest of the bot', async () => {
    type('music', 'join')
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(calls).toEqual([])
    expect(agents.deliver).not.toHaveBeenCalled()
  })

  it('exists only in servers', async () => {
    const script = new Client({ intents: [] })
    connect(script)
    await register({ client: script })
    expect(calls).toMatchObject([
      {
        method: 'POST',
        path: `/applications/${BOT}/commands`,
        body: { name: 'steno', contexts: [0], options: [{ name: 'join' }, { name: 'leave' }] },
      },
    ])
  })
})
