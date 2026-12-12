# Episodes, Participants and Invitations

Episodes support Draft, Scheduled, Ready, Live, Recording, Processing, Completed and Archived states. Transitions are validated server-side and destructive deletion is guarded.

Creating an episode transactionally allocates two guest invitation slots and seven founder invitation slots. The authenticated host is not represented by an invitation.

Participant profiles include name, designation, company/startup, project, biography and profile image. Designation is independent of authorization role. Images accept JPEG, PNG and WebP, are limited to 5 MiB, decoded, dimension-checked, resized and stored as normalized PNG objects.

Invitation modes are:

- Local: `http://localhost:7777/join/{code}`
- LAN: configured `FGL_LAN_URL` plus `/join/{code}`
- Public: `FGL_PUBLIC_URL` plus `/join/{code}`

Switching modes changes displayed and copied URLs without regenerating secrets. Localhost URLs work only on the host; LAN media generally requires HTTPS.

The waiting queue is capped at seven founders. The active founder is separate from the waiting count. Queue transitions, ordering and admission are transactional; a unique database index prevents two active founders per episode.

Participant flow: redeem invitation, confirm identity and consent, complete device checks, then enter the guest room or founder waiting room. Founders require host admission and readiness before entering the stage.
