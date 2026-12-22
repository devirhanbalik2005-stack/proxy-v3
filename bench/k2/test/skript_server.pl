#!/usr/bin/perl
# Skript-Server, kein Modell: spielt llama-server für server_pruefen.sh. Lauscht auf der
# Socket-Datei aus --host und antwortet fest. Pfade:
#   /health          200
#   /props           Angaben aus den Argumenten, nur mit Schlüssel (sonst 401)
#   /echo            gibt den Inhalt der Anfrage zurück, nur mit Schlüssel
#   /langsam         fünf Teile im Abstand von 300 ms (wie eine Antwort im Strom)
#   /wer             Benutzer, Netzgeräte und Ergebnis einer Verbindung zu 127.0.0.1:<port> im Netz
#                    der VM (gelingt sie, ist der Server nicht eingesperrt)
#   /ende            beendet den Server
use strict;
use warnings;
use IO::Socket::INET;
use IO::Socket::UNIX;

my %a;
while (@ARGV) {
    my $n = shift @ARGV;
    $a{$n} = $n eq '--no-webui' ? 1 : shift @ARGV;
}
my $schluessel = $ENV{LLAMA_API_KEY} // '';
my $seed = $a{'--seed'};
if ($a{'-m'} =~ /anderer-seed/) { $seed = 77 }
if ($a{'-m'} =~ /ohne-schluessel/) { $schluessel = '' }
$SIG{CHLD} = 'IGNORE';
my $l = IO::Socket::UNIX->new(Type => SOCK_STREAM, Local => $a{'--host'}, Listen => 16) or die "$a{'--host'}: $!";
$| = 1;
print "Skript-Server, kein Modell\n";
my $eltern = $$;
while (my $c = $l->accept) {
    next if fork;
    my $kopf = '';
    while (defined(my $z = <$c>)) { last if $z eq "\r\n"; $kopf .= $z }
    my ($pfad) = $kopf =~ m{^\S+ (\S+)};
    my $darf = $schluessel eq '' || $kopf =~ /^authorization: bearer \Q$schluessel\E\r$/im;
    my $senden = sub {
        my ($status, $text) = @_;
        print $c "HTTP/1.1 $status X\r\nContent-Type: application/json\r\nContent-Length: "
            . length($text) . "\r\nConnection: close\r\n\r\n$text";
    };
    if ($pfad eq '/health') { $senden->(200, '{"status":"ok"}') }
    elsif ($pfad eq '/langsam') {
        print $c "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        for my $i (1 .. 5) { print $c "teil$i\n"; $c->flush; select undef, undef, undef, 0.3 }
    }
    elsif ($pfad eq '/wer') {
        opendir my $d, '/sys/class/net' or die;
        my $netze = join ',', grep { !/^\./ } readdir $d;
        my $s = IO::Socket::INET->new(PeerAddr => "127.0.0.1:$a{'--port'}", Timeout => 2);
        my $leer = join ',', grep { -d $_ && !glob "$_/*" } qw(/home /root /tmp);
        $senden->(200, "uid=$< netze=$netze vm=" . ($s ? 'offen' : 'zu') . " leer=$leer\n");
    }
    elsif (!$darf) { $senden->(401, '{"error":"key"}') }
    elsif ($pfad eq '/props') {
        $senden->(200, qq({"default_generation_settings":{"params":{"seed":$seed,"temperature":0.7},)
            . qq("n_ctx":$a{'--ctx-size'}},"total_slots":$a{'--parallel'},"model_alias":"$a{'--alias'}",)
            . qq("model_path":"$a{'-m'}"}));
    }
    elsif ($pfad eq '/echo') {
        my ($n) = $kopf =~ /^content-length: (\d+)/im;
        read($c, my $inhalt, $n);
        $senden->(200, $inhalt);
    }
    elsif ($pfad eq '/ende') { kill 'KILL', $eltern }
    else { $senden->(404, '{}') }
    close $c;
    exit 0;
}
