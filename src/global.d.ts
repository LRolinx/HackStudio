import { SocketClient } from './Socket_Client'

declare global {
	interface Window {
		socket?: SocketClient
	}
}

export {}
