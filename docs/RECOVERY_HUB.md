# Private recovery hub

Use a server you own and trust. The owner and administrators can access the recovery channels, and permissions can change after the app checks them. The [offline export](USAGE.md#recovery) keeps everything on your machine.

1. Create your own bot in the [Discord Developer Portal](https://discord.com/developers/applications). Keep its token private.
2. Install it in the recovery server with **Manage Channels**, **View Channels**, **Send Messages** and **Read Message History**. No privileged gateway intent is needed.
3. Choose **Recover a backup → Create private bot hub** or run `./run.sh hub /path/to/file.bkup`. Enter the bot token at the hidden prompt.
4. Choose a server and whether to include relationships and DM contacts. Check the destination ID, channel names and message counts. Type `PUBLISH` to send or press Enter to cancel.

The bot creates a new category and channels for the available sections, including invitations grouped by folder. It denies View Channel to everyone and explicitly allows the owner and bot. It reads back the channel, parent and permission overwrites after creation and before each message. Mentions and embeds are disabled. The preview excludes raw settings, profile images, bio and backup files. Server names, contact names, IDs, warnings and invite codes in selected sections will be visible there.

Each run is limited to 250 messages. If publishing stops, check the category and confirmed message count before rerunning. Existing channels remain, and Discord may have processed the last request even if the response was lost.

You still follow invitations, add contacts, apply profile files and complete verification in Discord. The bot cannot renew expired links or restore arbitrary memberships. [Discord channel API](https://docs.discord.com/developers/resources/channel) · [Discord permissions](https://docs.discord.com/developers/topics/permissions)
