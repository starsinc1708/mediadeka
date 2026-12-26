# Граф архитектурных зависимостей

```mermaid
flowchart TD
    overview[architecture.overview]
    boundaries[architecture.module-boundaries]
    model[architecture.model]
    identity[domain.canonical-identity]
    identityDecision[decision.canonical-identity]
    verifiedImport[decision.verified-library-import]
    executors[runtime.executors]
    shutdown[runtime.graceful-shutdown]
    database[persistence.database]
    profileBackup[persistence.profile-backup]
    syncProtocol[media.device-sync]
    deviceSyncDecision[decision.device-sync]
    deviceSyncReview[decision.device-sync-review]
    pendingLike[decision.pending-like-intent]
    cache[cache.architecture]
    provider[integrations.provider-contract]
    auth[integrations.authentication]
    http[integrations.http-transport]
    openSubsonic[integrations.opensubsonic]
    lidarr[integrations.lidarr]
    spotifyConnect[integrations.spotify-connect]
    listenBrainz[integrations.listenbrainz]
    musicbrainz[integrations.musicbrainz]
    lrcRed[integrations.lrc-red]
    updates[integrations.release-updates]
    soloist[integrations.soloist]
    credentials[security.credentials]
    library[media.local-library]
    nativeLibrary[media.native-library]
    nativeFileMatching[domain.native-file-matching]
    nativeReleaseWatch[media.native-release-watch]
    nativeLibraryAcceptance[quality.native-library-acceptance]
    torrentAcquisition[media.torrent-acquisition]
    torrentWorkerDecision[decision.bundled-torrent-worker]
    localSearch[media.local-search]
    smartPlaylists[media.smart-playlists]
    smartPlaylistBinding[decision.smart-playlist-account-binding]
    recommendations[media.recommendations]
    tasteProfile[media.taste-profile]
    musicScope[media.musicscope-providers]
    musicScopeScope[media.musicscope-scope]
    musicScopeDecision[decision.musicscope-scope]
    librarySourcePresets[decision.library-source-presets]
    madokWave[media.madok-wave]
    audioAnalysis[media.audio-analysis]
    audioAnalysisDecision[decision.audio-analysis]
    listeningHistory[media.listening-history]
    personalization[media.personalization]
    personalizationConsent[decision.personalization-consent]
    statisticsScope[decision.listening-statistics-scope]
    sound[media.desktop-sound]
    soundInput[decision.desktop-audio-input]
    audioPipeline[media.audio-pipeline]
    audioOutputModes[decision.audio-output-modes]
    listeningRoom[media.shared-listening]
    listeningRoomTrust[decision.shared-listening-lan]
    android[media.android-playback]
    androidCast[media.android-cast]
    androidCastRelay[decision.android-cast-relay]
    androidTv[media.android-tv]
    androidSession[decision.android-media-session]
    dlna[media.dlna-output]
    video["media.local-video · файлы и TorrServer"]
    videoLibrary[media.video-library]
    videoLibraryDecision[decision.video-library]
    navigation[gui.navigation]
    unifiedMusicPages[gui.unified-music-pages]
    unifiedMusicPagesQa[quality.unified-music-pages]
    localization[gui.localization]
    interaction[gui.interaction]
    desktopControls[gui.desktop-controls]
    musicscopeUx[gui.musicscope-ux]
    musicscopeAcceptance[gui.musicscope-visual-acceptance]
    futureSurfaces[gui.future-surfaces-ux]
    gates[quality.quality-gates]
    ciWave[quality.ci-wave]
    betaReadiness[quality.beta-release-readiness]
    externalAcceptance[quality.external-acceptance]
    dockerAcceptance[quality.docker-acceptance]
    baseline[quality.performance-baseline]
    testing[quality.testing-strategy]
    provenance[quality.artifact-provenance]
    backupAudit[quality.backup-audit]
    visualMatrix[quality.visual-matrix]
    nativeScenarios[quality.native-scenarios]
    licenseAudit[quality.license-audit]
    orchestration[quality.agent-orchestration]
    agentSkills[quality.agent-skills]
    userActions[quality.user-actions]
    directive[quality.engineering-directive]
    searchResearch[research.search-technologies]
    audioDspResearch[research.audio-dsp]
    videoCatalogsResearch[research.video-catalogs]
    providerMatrixResearch[research.provider-matrix]
    platformsResearch[research.platforms]
    architectureAuditResearch[research.architecture-audit]
    recordingRecognition[research.recording-recognition]
    fingerprintCandidates[decision.local-fingerprint-candidates]
    musicscopeComposition[research.musicscope-composition]
    providerExtensions[research.provider-extensions]
    extensionBoundaries[decision.provider-extension-boundaries]
    deviceSync[research.device-sync]
    deviceSyncResolution[research.device-sync-resolution]
    advancedTechnologyHandoff[research.advanced-technology-handoff]
    localFirstResearch[research.local-first-library]
    localFirstPersonal[research.local-first-personal-media]
    localFirstIdentity[research.local-first-identity]
    localFirstAcquisition[research.local-first-acquisition]
    localFirstProviders[research.local-first-providers]
    localFirstRecommendations[research.local-first-recommendations]
    localFirstUnified[research.local-first-unified]

    overview --> boundaries
    overview --> model
    identity --> model
    identity --> provider
    identity --> musicbrainz
    identity --> database
    verifiedImport --> identity
    verifiedImport --> database
    verifiedImport --> nativeLibrary
    verifiedImport --> torrentAcquisition
    verifiedImport --> provider
    verifiedImport --> executors
    identityDecision --> identity
    identityDecision --> localFirstPersonal
    identityDecision --> database
    boundaries --> model
    overview --> executors
    shutdown --> executors
    shutdown --> database
    pendingLike --> shutdown
    pendingLike --> database
    cache --> database
    cache --> auth
    cache --> http
    cache --> executors
    auth --> http
    auth --> credentials
    auth --> executors
    http --> credentials
    openSubsonic --> provider
    openSubsonic --> auth
    openSubsonic --> http
    openSubsonic --> database
    openSubsonic --> credentials
    lidarr --> http
    lidarr --> auth
    lidarr --> credentials
    library --> lidarr
    localSearch --> lidarr
    spotifyConnect --> provider
    spotifyConnect --> auth
    spotifyConnect --> http
    spotifyConnect --> executors
    listenBrainz --> provider
    listenBrainz --> http
    listenBrainz --> credentials
    lrcRed --> model
    lrcRed --> cache
    lrcRed --> http
    musicbrainz --> provider
    musicbrainz --> http
    musicbrainz --> model
    updates --> http
    updates --> executors
    soloist --> credentials
    soloist --> localization
    credentials --> database
    library --> database
    library --> executors
    nativeLibrary --> library
    nativeLibrary --> localSearch
    nativeLibrary --> identity
    nativeLibrary --> musicbrainz
    nativeLibrary --> database
    nativeLibrary --> executors
    nativeFileMatching --> identity
    nativeFileMatching --> database
    nativeFileMatching --> musicbrainz
    nativeReleaseWatch --> library
    nativeReleaseWatch --> database
    nativeReleaseWatch --> executors
    nativeLibraryAcceptance --> testing
    nativeLibraryAcceptance --> provenance
    smartPlaylists --> database
    smartPlaylists --> listeningHistory
    smartPlaylistBinding --> smartPlaylists
    smartPlaylistBinding --> database
    smartPlaylistBinding --> profileBackup
    listeningHistory --> sound
    listeningHistory --> database
    listeningHistory --> executors
    personalization --> listenBrainz
    personalization --> recommendations
    personalization --> listeningHistory
    personalization --> provider
    personalization --> credentials
    personalization --> database
    personalizationConsent --> personalization
    personalizationConsent --> listenBrainz
    statisticsScope --> listeningHistory
    statisticsScope --> cache
    shutdown --> listeningHistory
    shutdown --> dlna
    shutdown --> listeningRoom
    sound --> executors
    sound --> database
    sound --> cache
    sound --> dlna
    sound --> localization
    sound --> provider
    sound --> soloist
    sound -.-> library
    soundInput --> sound
    soundInput --> provider
    soundInput --> soloist
    audioPipeline --> sound
    audioPipeline --> soundInput
    audioPipeline --> soloist
    audioPipeline --> dlna
    audioPipeline --> database
    audioPipeline --> localization
    audioOutputModes --> audioPipeline
    audioOutputModes --> sound
    audioOutputModes --> soundInput
    audioOutputModes --> soloist
    audioOutputModes --> audioDspResearch
    listeningRoom --> sound
    listeningRoom --> openSubsonic
    listeningRoom --> database
    listeningRoom --> executors
    listeningRoom --> credentials
    listeningRoomTrust --> listeningRoom
    androidSession --> android
    androidCast --> android
    androidCastRelay --> androidCast
    androidTv --> credentials
    dlna --> localization
    dlna --> executors
    video --> executors
    video --> database
    video --> interaction
    videoLibrary --> model
    videoLibrary --> database
    videoLibrary --> video
    videoLibrary --> library
    videoLibrary --> videoCatalogsResearch
    videoLibraryDecision --> videoLibrary
    videoLibraryDecision --> database
    videoLibraryDecision --> video
    videoLibraryDecision --> model
    videoLibraryDecision --> videoCatalogsResearch
    navigation --> executors
    navigation --> database
    navigation --> boundaries
    navigation --> smartPlaylists
    navigation --> videoLibrary
    unifiedMusicPages --> navigation
    unifiedMusicPages --> interaction
    unifiedMusicPages --> nativeReleaseWatch
    unifiedMusicPagesQa --> musicscopeAcceptance
    unifiedMusicPagesQa --> provenance
    localization --> boundaries
    localization --> database
    localization --> shutdown
    video --> localization
    interaction --> executors
    interaction --> provider
    interaction --> recommendations
    interaction --> spotifyConnect
    interaction --> lrcRed
    interaction --> database
    interaction --> dlna
    interaction --> listeningRoom
    interaction --> localization
    desktopControls --> database
    desktopControls --> executors
    desktopControls --> shutdown
    desktopControls --> listeningRoom
    musicscopeUx --> navigation
    musicscopeUx --> interaction
    musicscopeUx --> desktopControls
    musicscopeUx --> musicScope
    musicscopeUx --> musicScopeScope
    musicscopeUx --> visualMatrix
    musicscopeAcceptance --> musicscopeUx
    musicscopeAcceptance --> visualMatrix
    musicscopeAcceptance --> provenance
    futureSurfaces --> musicscopeUx
    futureSurfaces --> interaction
    futureSurfaces --> navigation
    futureSurfaces --> sound
    futureSurfaces --> listeningHistory
    futureSurfaces --> recommendations
    futureSurfaces --> smartPlaylists
    futureSurfaces --> cache
    futureSurfaces --> video
    futureSurfaces --> videoLibrary
    futureSurfaces --> dlna
    futureSurfaces --> listeningRoom
    futureSurfaces --> localization
    futureSurfaces --> visualMatrix
    provider --> boundaries
    testing --> executors
    testing --> cache
    testing --> video
    testing --> interaction
    testing --> localization
    testing --> desktopControls
    testing --> updates
    testing --> dlna
    testing --> sound
    testing --> listeningRoom
    testing --> androidTv
    testing --> androidCast
    testing --> smartPlaylists
    testing --> listeningHistory
    testing --> recommendations
    recommendations --> provider
    recommendations --> database
    recommendations --> executors
    recommendations --> tasteProfile
    tasteProfile -.- listenBrainz
    tasteProfile -.- madokWave
    musicScope --> model
    musicScope --> provider
    musicScope --> navigation
    musicScope --> library
    musicScope --> recommendations
    musicScope --> listeningHistory
    musicScope --> interaction
    musicScope --> database
    musicScopeScope --> musicScope
    musicScopeScope --> provider
    musicScopeScope --> navigation
    musicScopeScope --> model
    musicScopeScope --> recommendations
    musicScopeScope --> database
    musicScopeDecision --> musicScopeScope
    musicScopeDecision --> musicScope
    musicScopeDecision --> provider
    musicScopeDecision --> navigation
    musicScopeDecision --> model
    musicScopeDecision --> recommendations
    musicScopeDecision --> database
    librarySourcePresets --> musicScopeDecision
    librarySourcePresets --> musicScopeScope
    librarySourcePresets --> database
    madokWave --> recommendations
    madokWave --> library
    madokWave --> database
    audioAnalysis --> library
    audioAnalysis --> madokWave
    audioAnalysis --> sound
    audioAnalysis --> executors
    audioAnalysis --> database
    audioAnalysis --> licenseAudit
    audioAnalysisDecision --> audioAnalysis
    audioAnalysisDecision --> madokWave
    audioAnalysisDecision --> sound
    audioAnalysisDecision --> licenseAudit
    baseline --> testing
    baseline --> executors
    baseline --> cache
    baseline --> database
    baseline --> library
    baseline --> interaction
    gates --> baseline
    gates --> testing
    gates --> interaction
    visualMatrix --> gates
    visualMatrix --> testing
    nativeScenarios --> visualMatrix
    nativeScenarios --> testing
    nativeScenarios --> baseline
    nativeScenarios --> gates
    licenseAudit --> gates
    licenseAudit --> directive
    licenseAudit --> provider
    directive -.-> gates
    provenance --> directive
    provenance --> gates
    backupAudit --> gates
    backupAudit --> provenance
    ciWave --> gates
    ciWave --> orchestration
    ciWave --> provenance
    betaReadiness --> gates
    betaReadiness --> ciWave
    betaReadiness --> licenseAudit
    betaReadiness --> testing
    betaReadiness --> updates
    betaReadiness --> userActions
    externalAcceptance --> betaReadiness
    externalAcceptance --> provenance
    externalAcceptance --> testing
    externalAcceptance --> auth
    externalAcceptance --> spotifyConnect
    externalAcceptance --> soloist
    externalAcceptance --> updates
    externalAcceptance --> dlna
    externalAcceptance --> androidCast
    dockerAcceptance --> auth
    dockerAcceptance --> openSubsonic
    dockerAcceptance --> testing
    dockerAcceptance --> video
    orchestration --> directive
    orchestration --> gates
    orchestration --> agentSkills
    agentSkills --> directive
    agentSkills --> gates
    orchestration --> provenance
    userActions --> orchestration
    userActions --> dlna
    userActions --> androidCast
    userActions --> updates
    userActions --> provider
    userActions --> lrcRed
    userActions --> soloist
    userActions --> smartPlaylistBinding
    userActions --> audioAnalysis
    userActions --> syncProtocol
    searchResearch --> library
    searchResearch --> provider
    searchResearch --> database
    searchResearch --> localSearch
    localSearch --> library
    localSearch --> provider
    localSearch --> database
    localSearch --> cache
    localSearch --> musicScopeScope
    futureSurfaces --> localSearch
    audioDspResearch --> sound
    audioDspResearch --> soundInput
    audioDspResearch --> audioPipeline
    audioDspResearch --> madokWave
    audioDspResearch --> cache
    videoCatalogsResearch --> video
    videoCatalogsResearch --> database
    videoCatalogsResearch --> provider
    videoCatalogsResearch --> sound
    providerMatrixResearch --> provider
    providerMatrixResearch --> auth
    providerMatrixResearch --> http
    providerMatrixResearch --> musicScope
    platformsResearch --> androidTv
    platformsResearch --> androidCast
    platformsResearch --> dlna
    platformsResearch --> spotifyConnect
    platformsResearch --> executors
    platformsResearch --> sound
    platformsResearch --> android
    platformsResearch -.-> deviceSyncDecision
    architectureAuditResearch --> boundaries
    architectureAuditResearch --> overview
    architectureAuditResearch --> directive
    architectureAuditResearch --> gates
    architectureAuditResearch --> orchestration
    recordingRecognition --> identity
    recordingRecognition --> musicbrainz
    recordingRecognition --> library
    recordingRecognition --> licenseAudit
    recordingRecognition --> database
    fingerprintCandidates --> recordingRecognition
    fingerprintCandidates --> identityDecision
    fingerprintCandidates --> identity
    musicscopeComposition --> musicScope
    musicscopeComposition --> musicScopeScope
    musicscopeComposition --> model
    musicscopeComposition --> database
    musicscopeComposition --> identity
    musicscopeComposition -.-> librarySourcePresets
    providerExtensions --> provider
    extensionBoundaries --> providerExtensions
    extensionBoundaries --> provider
    extensionBoundaries --> credentials
    providerExtensions --> auth
    providerExtensions --> http
    providerExtensions --> credentials
    providerExtensions --> boundaries
    providerExtensions --> licenseAudit
    deviceSync --> database
    profileBackup --> database
    profileBackup --> credentials
    syncProtocol --> deviceSyncDecision
    syncProtocol --> database
    syncProtocol --> profileBackup
    syncProtocol --> credentials
    syncProtocol --> smartPlaylists
    deviceSyncDecision --> deviceSync
    deviceSyncDecision --> database
    deviceSyncDecision --> profileBackup
    deviceSyncDecision --> credentials
    deviceSyncDecision --> listeningRoom
    deviceSync --> credentials
    deviceSync --> listeningRoom
    deviceSync --> listeningHistory
    deviceSync --> musicScopeScope
    deviceSyncReview --> deviceSyncDecision
    deviceSyncReview --> deviceSync
    deviceSyncReview --> profileBackup
    deviceSyncReview --> database
    deviceSyncReview --> credentials
    deviceSyncReview --> listeningRoom
    deviceSyncReview --> listeningHistory
    deviceSyncReview --> smartPlaylists
    deviceSyncResolution --> deviceSyncReview
    deviceSyncResolution --> deviceSyncDecision
    deviceSyncResolution --> deviceSync
    deviceSyncResolution --> profileBackup
    deviceSyncResolution --> credentials
    advancedTechnologyHandoff --> recordingRecognition
    advancedTechnologyHandoff --> musicscopeComposition
    advancedTechnologyHandoff --> providerExtensions
    advancedTechnologyHandoff --> deviceSync
    torrentAcquisition --> library
    torrentAcquisition --> sound
    torrentAcquisition --> database
    localFirstResearch --> identity
    localFirstResearch --> database
    localFirstResearch --> provider
    localFirstResearch --> musicScopeScope
    localFirstResearch --> recommendations
    localFirstPersonal --> database
    localFirstPersonal --> openSubsonic
    localFirstIdentity --> identity
    localFirstIdentity --> musicbrainz
    localFirstAcquisition --> recordingRecognition
    localFirstAcquisition --> licenseAudit
    localFirstProviders --> provider
    localFirstProviders --> providerExtensions
    localFirstRecommendations --> recommendations
    localFirstRecommendations --> listenBrainz
    localFirstUnified --> musicScopeScope
    localFirstUnified --> musicscopeComposition
    localFirstResearch -. отчёт .-> localFirstPersonal
    localFirstResearch -. отчёт .-> localFirstIdentity
    localFirstResearch -. отчёт .-> localFirstAcquisition
    localFirstResearch -. отчёт .-> localFirstProviders
    localFirstResearch -. отчёт .-> localFirstRecommendations
    localFirstResearch -. отчёт .-> localFirstUnified
    torrentWorkerDecision --> torrentAcquisition
    torrentWorkerDecision --> provenance
```

Пунктирные обратные связи вычисляются из `depends_on` спецификаций; `used_by` в
метаданных документов дублирует их для навигации в GitHub и IDE.
